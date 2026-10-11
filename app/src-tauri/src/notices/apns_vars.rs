//! Apple push's declared variables, as the desktop app reads them: this app's environment, else a
//! new terminal's, through the same lookup `hylla serve` uses (`hylla_config::login_shell`). An app
//! opened from Finder or the Dock holds launchd's environment, which has none of a person's shell
//! exports.

use hylla_config::EnvThenLoginShell;

/// This app's environment, else that of the account's login shell, found as the terminal emulator
/// itself finds it.
#[must_use]
pub(crate) fn app_then_terminal() -> EnvThenLoginShell {
    #[cfg(unix)]
    {
        EnvThenLoginShell::shell(crate::modules::pty::shell_init::login_shell_path())
    }
    #[cfg(not(unix))]
    {
        EnvThenLoginShell::login_shell()
    }
}
