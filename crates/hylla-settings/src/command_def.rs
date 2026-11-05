//! Saved workflow commands (DL-725 item 1): the declared argv a workflow `command` step runs, its
//! working directory, and the NAMES of the environment variables it is handed — plus the user's
//! command policy.
//!
//! A step names a saved command by id; only a saved command runs. `argv` is stored verbatim and
//! never shell-split, exactly as a harness profile's is. There is no field for an environment
//! VALUE: a value is read from the environment when the command runs, so nothing here can hold
//! one.
//!
//! The policy is one `settings` row, [`COMMAND_POLICY_KEY`]. With no row the shipped seed
//! (`seed/command_policy.json`) applies, so a reset is a delete.

use camino::Utf8PathBuf;
use hylla_config::EnvVarName;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::db::{Query, Row, Value};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// The `settings` key holding the user's [`CommandPolicy`].
pub const COMMAND_POLICY_KEY: &str = "command.policy";

const SEED_COMMAND_POLICY: &str = include_str!("../seed/command_policy.json");

/// Declaration-site label handed to the name validator for a refused `env_names` element.
const ENV_NAMES_FIELD: &str = "command_definitions.env_names";

/// One saved command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDefinition {
    /// The id a workflow step names.
    pub id: String,
    /// The full argv, `argv[0]` the program. Absolute, unless `PATH` is among
    /// [`Self::env_names`]: the spawn clears the environment, so a bare name would otherwise
    /// resolve against nothing the user declared.
    pub argv: Vec<String>,
    /// Absolute working directory the command runs in. A working directory is not confinement;
    /// the OS sandbox is.
    pub cwd: Utf8PathBuf,
    /// NAMES of the variables the command is handed, read from the environment when it runs. A
    /// name the environment does not hold refuses the run, naming it.
    pub env_names: Vec<String>,
}

/// The user's rules over which programs a saved command may run.
///
/// No `Default`: an empty policy is spelled where it is meant, in the shipped seed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandPolicy {
    /// Programs no saved command may run. An entry matches `argv[0]` exactly, or its final path
    /// component, so `rm` refuses both `rm` and `/bin/rm`.
    pub deny: Vec<String>,
}

impl CommandPolicy {
    /// The deny entry `program` matches, if any.
    #[must_use]
    pub fn denies(&self, program: &str) -> Option<&str> {
        let base = program.rsplit('/').next().unwrap_or(program);
        self.deny
            .iter()
            .find(|entry| entry.as_str() == program || entry.as_str() == base)
            .map(String::as_str)
    }

    fn check(&self) -> Result<(), SettingsError> {
        match self.deny.iter().position(|e| e.trim().is_empty()) {
            Some(position) => Err(SettingsError::InvalidCommandPolicy {
                reason: format!("deny entry {position} is blank"),
            }),
            None => Ok(()),
        }
    }
}

/// The shipped policy, parsed; a malformed seed is a build defect surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_command_policy() -> Result<CommandPolicy, SettingsError> {
    Ok(serde_json::from_str(SEED_COMMAND_POLICY)?)
}

/// Why `def` cannot be saved, or `None`. Reasons name fields and positions, never stored values
/// beyond the id the caller chose.
fn refusal(def: &CommandDefinition) -> Option<String> {
    if def.id.trim().is_empty() || def.id.trim() != def.id {
        return Some("id is blank or padded".to_owned());
    }
    let Some(program) = def.argv.first() else {
        return Some("argv is empty".to_owned());
    };
    if program.trim().is_empty() {
        return Some("argv[0] is blank".to_owned());
    }
    if let Some(position) = def.env_names.iter().enumerate().find_map(|(i, name)| {
        EnvVarName::parse(ENV_NAMES_FIELD, name.clone())
            .is_err()
            .then_some(i)
    }) {
        return Some(format!(
            "env_names[{position}] is not an environment variable name"
        ));
    }
    if !program.starts_with('/') && !def.env_names.iter().any(|n| n == "PATH") {
        return Some(
            "argv[0] is not an absolute path and PATH is not among env_names; the command runs \
             with only the declared variables"
                .to_owned(),
        );
    }
    if !def.cwd.is_absolute() {
        return Some("cwd is not an absolute path".to_owned());
    }
    None
}

const COLUMNS: &str = "id, argv, cwd, env_names";

const UPSERT_SQL: &str = "INSERT INTO command_definitions (id, argv, cwd, env_names, updated_at)
     VALUES (?1, ?2, ?3, ?4, ?5)
     ON CONFLICT(id) DO UPDATE SET
        argv = excluded.argv, cwd = excluded.cwd,
        env_names = excluded.env_names, updated_at = excluded.updated_at";

/// Decodes a stored JSON string array untyped, so no stored element renders into an error.
fn strings(id: &str, column: &str, raw: &str) -> Result<Vec<String>, SettingsError> {
    let corrupt = || {
        SettingsError::CorruptRow(format!(
            "command_definitions.{column} is not a JSON string array for command {id:?}"
        ))
    };
    let Ok(Json::Array(items)) = serde_json::from_str::<Json>(raw) else {
        return Err(corrupt());
    };
    items
        .into_iter()
        .map(|item| match item {
            Json::String(s) => Ok(s),
            _ => Err(corrupt()),
        })
        .collect()
}

fn row_to_def(row: &Row) -> Result<CommandDefinition, SettingsError> {
    let id: String = row.get(0).seal()?;
    let argv: String = row.get(1).seal()?;
    let cwd: String = row.get(2).seal()?;
    let env_names: String = row.get(3).seal()?;
    Ok(CommandDefinition {
        argv: strings(&id, "argv", &argv)?,
        env_names: strings(&id, "env_names", &env_names)?,
        cwd: Utf8PathBuf::from(cwd),
        id,
    })
}

impl SettingsDb {
    /// Saves `def`, replacing any command saved under its id.
    ///
    /// # Errors
    /// [`SettingsError::InvalidCommandDefinition`] before any write for a blank id, an empty
    /// argv, a relative `argv[0]` with no `PATH` declared, a relative `cwd` or an env name that
    /// is not a variable name; JSON, timestamp or driver failures.
    pub async fn command_def_upsert(&self, def: &CommandDefinition) -> Result<(), SettingsError> {
        if let Some(reason) = refusal(def) {
            return Err(SettingsError::InvalidCommandDefinition {
                id: def.id.clone(),
                reason,
            });
        }
        let params = vec![
            Value::Text(def.id.clone()),
            Value::Text(serde_json::to_string(&def.argv)?),
            Value::Text(def.cwd.as_str().to_owned()),
            Value::Text(serde_json::to_string(&def.env_names)?),
            Value::Text(util::now_rfc3339()?),
        ];
        execute_with_lock_retry(
            || self.conn().execute(UPSERT_SQL, params.clone()),
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// The command saved under `id`; a miss is `Ok(None)`.
    ///
    /// # Errors
    /// A stored row that does not decode, or driver failures.
    pub async fn command_def_get(
        &self,
        id: &str,
    ) -> Result<Option<CommandDefinition>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {COLUMNS} FROM command_definitions WHERE id = ?1"),
                [Value::Text(id.to_owned())],
            )
            .await
            .seal()?;
        rows.next().map(|row| row_to_def(&row)).transpose()
    }

    /// Every saved command, ordered by id. `limit = None` drains every row; an explicit limit
    /// truncates and says so.
    ///
    /// # Errors
    /// A stored row that does not decode, or driver failures.
    pub async fn command_def_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<CommandDefinition>, SettingsError> {
        util::list_drained(
            self.conn(),
            &format!("SELECT {COLUMNS} FROM command_definitions ORDER BY id"),
            limit,
            row_to_def,
        )
        .await
    }

    /// Deletes the command saved under `id`; `true` when a row was removed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn command_def_delete(&self, id: &str) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(id.to_owned())];
        let removed = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM command_definitions WHERE id = ?1 RETURNING id",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(removed > 0)
    }

    /// The user's command policy, or the shipped one when none is declared.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a valid [`CommandPolicy`]; a
    /// malformed shipped seed; driver failures.
    pub async fn command_policy(&self) -> Result<CommandPolicy, SettingsError> {
        let Some(entry) = self.setting_get(COMMAND_POLICY_KEY).await? else {
            return shipped_command_policy();
        };
        let policy: CommandPolicy = serde_json::from_value(entry.value).map_err(|e| {
            SettingsError::CorruptRow(format!("settings `{COMMAND_POLICY_KEY}`: {e}"))
        })?;
        policy.check().map_err(|e| {
            SettingsError::CorruptRow(format!("settings `{COMMAND_POLICY_KEY}`: {e}"))
        })?;
        Ok(policy)
    }

    /// Declares the command policy, replacing any earlier one.
    ///
    /// # Errors
    /// [`SettingsError::InvalidCommandPolicy`] before any write for a blank deny entry;
    /// serialization, timestamp or driver failures.
    pub async fn command_policy_set(&self, policy: &CommandPolicy) -> Result<(), SettingsError> {
        policy.check()?;
        self.setting_set(COMMAND_POLICY_KEY, &serde_json::to_value(policy)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deny_entry_matches_the_program_or_its_final_component() {
        let policy = CommandPolicy {
            deny: vec!["rm".to_owned(), "/usr/bin/curl".to_owned()],
        };
        assert_eq!(policy.denies("/bin/rm"), Some("rm"));
        assert_eq!(policy.denies("rm"), Some("rm"));
        assert_eq!(policy.denies("/usr/bin/curl"), Some("/usr/bin/curl"));
        assert_eq!(policy.denies("/opt/curl"), None);
        assert_eq!(policy.denies("/bin/rmdir"), None);
    }

    #[test]
    fn the_shipped_policy_denies_nothing() {
        assert_eq!(
            shipped_command_policy().expect("seed parses"),
            CommandPolicy { deny: Vec::new() }
        );
    }
}
