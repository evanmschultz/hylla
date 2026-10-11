//! What a new terminal window's environment holds. An app opened from Finder, the Dock or
//! Spotlight inherits launchd's environment, never the one a person's shell startup files build,
//! so anything that must match their terminal is read from a shell started the way a terminal
//! starts one (`hylla_config::login_shell`, shared with `hylla serve`).

#[cfg(unix)]
use std::collections::HashMap;

#[cfg(unix)]
use hylla_config::login_shell::{read_terminal_env, terminal_shell, PRINT_ENV};

/// The environment a new terminal window has: its PATH, and the shell it runs.
#[cfg(unix)]
pub(crate) fn terminal_env() -> Option<HashMap<String, String>> {
    let shell = crate::modules::pty::shell_init::login_shell_path();
    read_terminal_env(&mut terminal_shell(&shell, PRINT_ENV))
}
