//! The terminal-session daemon's own program, bundled beside the app's
//! executable. A process is listed under the name of the file it runs, so the
//! daemon runs from this file, never the app's, and nobody ends it for the app.

// The daemon catches a panic in one of its pieces and serves on, which works only where
// panics unwind.
#[cfg(not(panic = "unwind"))]
compile_error!(
    "this program must unwind on panic: one that aborts ends the session daemon and every \
     terminal with it. Remove `panic = \"abort\"` from the profile that builds it \
     ([profile.*] in app/src-tauri/Cargo.toml), and any `-C panic=abort` from RUSTFLAGS or a \
     cargo config."
);

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    #[cfg(target_os = "macos")]
    if std::env::args_os().skip(1).eq(["--app-keeper"]) {
        return hylla_core::keeper::run();
    }
    hylla_core::main_from(std::env::args_os())
}

#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("hylla-sessions serves on a unix socket, which this platform does not have");
    std::process::ExitCode::FAILURE
}
