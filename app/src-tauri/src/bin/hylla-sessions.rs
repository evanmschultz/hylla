//! The terminal-session daemon's own program, bundled beside the app's
//! executable. A process is listed under the name of the file it runs, so the
//! daemon runs from this file, never the app's, and nobody ends it for the app.

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    hylla_sessions::serve::main_from(std::env::args_os())
}

#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("hylla-sessions serves on a unix socket, which this platform does not have");
    std::process::ExitCode::FAILURE
}
