// No release build ships this program: the installed daemon is the desktop app's own. A build
// that ships it must unwind on panic, as the app's does.
#[cfg(unix)]
fn main() -> std::process::ExitCode {
    #[cfg(debug_assertions)]
    if hylla_config::sessions_env::sessions_test_fault("trace-handover") {
        use std::io::Write;
        let _ = std::io::stderr()
            .write_all(format!("[handover-trace] pid={} entry\n", std::process::id()).as_bytes());
    }
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // The app's own entry first, so this crate's suites run a daemon the way
    // an older app ran it: from its executable, behind the app's argument.
    if let Some(code) = hylla_sessions::serve::app_entry(&argv) {
        return code;
    }
    hylla_sessions::serve::main_from(argv)
}

#[cfg(not(unix))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("hylla-sessions serves on a unix socket, which this platform does not have")
}
