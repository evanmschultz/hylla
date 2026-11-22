//! One command run's record: what was asked, how it ran, and where its output lies.
//!
//! The record is JSON through serde derives, in a shape fixed by its schema version. A reader
//! checks the version first and refuses one it does not know, so a newer record is never read as
//! an older one. Every field must be present; an optional one is written and read as `null`.
//! Extra fields are ignored. No read error quotes the record, since serde's own messages may.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// The schema version written for new runs. Version 1 records have no request key.
pub const COMMAND_RUN_SCHEMA_VERSION: u64 = 2;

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
    #[error("the record has schema version {found}, and this reader knows versions 1 and 2")]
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
    /// The record as stored JSON.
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
        if self.schema_version == 1
            && let Value::Object(fields) = &mut value
        {
            fields.remove("request_key");
        }
        Ok(value)
    }

    /// Reads a stored record. Every field must be present; an optional one may be `null`.
    ///
    /// # Errors
    /// [`RecordReadError::NotAnObject`]; [`RecordReadError::UnknownSchemaVersion`] for any
    /// version other than 1 or 2; [`RecordReadError::Shape`] for a missing version or any other missing,
    /// mistyped or unknown value.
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
        if found != COMMAND_RUN_SCHEMA_VERSION {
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
        value["schema_version"] = json!(3);
        // A newer record may have other fields; the version is still what is named.
        value.as_object_mut().expect("an object").remove("asker");
        let refused = CommandRunRecord::from_json(&value).expect_err("version 3 is unknown");
        assert!(matches!(
            refused,
            RecordReadError::UnknownSchemaVersion { found: 3 }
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
