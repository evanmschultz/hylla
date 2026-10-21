//! Child commands must not inherit the operator's Hylla paths or declarations.

use std::ffi::OsStr;
use std::process::Command;

/// Keep non-Hylla environment, including PATH and fixture credentials. Apply
/// fixture HYLLA declarations after this call so they win over removals.
pub fn fixture_command(executable: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(executable);
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"HYLLA_") {
            command.env_remove(key);
        }
    }
    command
}
