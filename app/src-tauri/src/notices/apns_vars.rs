//! Apple push's declared variables, as the desktop app reads them. An app opened from Finder or
//! the Dock holds launchd's environment, which has none of a person's shell exports. So a variable
//! missing from this process is read from a new terminal's environment, asking that shell for the
//! declared names and no others.

use hylla_config::{resolve_secret_from_env, EnvVarName};
use hylla_mcp::notify::apns::ApnsVars;
use hylla_mcp::notify::NotifyError;

/// The places looked, as a refusal names them.
#[cfg(unix)]
const LOOKED_IN_BOTH: &str =
    "this app's environment and a new terminal's (an interactive login shell)";
#[cfg(unix)]
const LOOKED_IN_UNREAD_SHELL: &str =
    "this app's environment, and a new terminal's environment could not be read";
#[cfg(not(unix))]
const LOOKED_IN_BOTH: &str = "this app's environment";

/// This app's environment, else a new terminal's.
#[derive(Debug, Clone, Default)]
pub struct AppThenTerminal {
    /// The shell standing in for a new terminal; `None` is the account's login shell, found at
    /// send time.
    shell: Option<String>,
}

impl AppThenTerminal {
    /// Reads a missing variable from the account's login shell.
    #[must_use]
    pub const fn login_shell() -> Self {
        Self { shell: None }
    }

    /// Reads a missing variable from `shell`, started as a terminal starts it.
    #[must_use]
    pub fn shell(shell: impl Into<String>) -> Self {
        Self {
            shell: Some(shell.into()),
        }
    }
}

fn absent(name: &EnvVarName, looked_in: &'static str) -> NotifyError {
    NotifyError::ApnsCredentialAbsent {
        var: name.as_str().to_owned(),
        looked_in,
    }
}

/// A value that counts: blank is the same as unset, as it is for this process's own environment.
fn present(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

impl ApnsVars for AppThenTerminal {
    fn values(&self, names: [&EnvVarName; 3]) -> Result<[String; 3], NotifyError> {
        let mut values: [Option<String>; 3] =
            names.map(|name| resolve_secret_from_env(name).ok().and_then(|v| present(&v)));

        #[cfg(unix)]
        {
            let missing: Vec<&str> = names
                .iter()
                .zip(&values)
                .filter(|(_, value)| value.is_none())
                .map(|(name, _)| name.as_str())
                .collect();
            if let Some(first) = missing.first() {
                let shell = self
                    .shell
                    .clone()
                    .unwrap_or_else(crate::modules::pty::shell_init::login_shell_path);
                let Some(found) = crate::terminal_env::terminal_vars(&shell, &missing) else {
                    return Err(NotifyError::ApnsCredentialAbsent {
                        var: (*first).to_owned(),
                        looked_in: LOOKED_IN_UNREAD_SHELL,
                    });
                };
                for (name, value) in names.iter().zip(values.iter_mut()) {
                    if value.is_none() {
                        *value = found.get(name.as_str()).and_then(|v| present(v));
                    }
                }
            }
        }

        let [team, key_id, key_path] = values;
        Ok([
            team.ok_or_else(|| absent(names[0], LOOKED_IN_BOTH))?,
            key_id.ok_or_else(|| absent(names[1], LOOKED_IN_BOTH))?,
            key_path.ok_or_else(|| absent(names[2], LOOKED_IN_BOTH))?,
        ])
    }
}
