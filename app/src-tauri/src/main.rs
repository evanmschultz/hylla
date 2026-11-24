// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// This executable can serve as the session daemon (`app_entry` below), and the daemon catches a
// panic in one of its pieces and serves on, which works only where panics unwind.
#[cfg(not(panic = "unwind"))]
compile_error!(
    "this program must unwind on panic: one that aborts ends the session daemon and every \
     terminal with it. Remove `panic = \"abort\"` from the profile that builds it \
     ([profile.*] in app/src-tauri/Cargo.toml), and any `-C panic=abort` from RUSTFLAGS or a \
     cargo config."
);

fn main() -> std::process::ExitCode {
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    // An older build's terminal-session daemon restarting this executable to
    // hand its terminals over, or this executable started as the daemon, which
    // then serves with the core's host; it must never open a window or read the
    // app's state. The daemon itself runs as its own program, `hylla-sessions`.
    #[cfg(unix)]
    if let Some(code) = hylla_core::app_entry(&argv) {
        return code;
    }
    // First, before any window: an agent this app spawned launched it as its lagom gate or as the
    // MCP server behind that gate, and stdout is that agent's JSON-RPC channel from the first byte.
    if let Some(invocation) = hylla_fe_api::gate_invocation(&argv) {
        let served = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())
            .and_then(|runtime| {
                let invocation = invocation.map_err(|e| e.to_string())?;
                runtime
                    .block_on(hylla_fe_api::serve_gate(invocation))
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = served {
            eprintln!("hylla gate: {e}");
            return std::process::ExitCode::FAILURE;
        }
        return std::process::ExitCode::SUCCESS;
    }
    // The app carries the CLI: "Install hylla command" links this binary onto PATH as `hylla`,
    // and under that name it is the CLI and never opens a window.
    if hylla_cli::host::invoked_as_command(&argv) {
        return hylla_cli::host::main_with(argv);
    }
    if let Some(code) = hylla_cli::host::serve_main(argv) {
        return code;
    }

    #[cfg(target_os = "macos")]
    {
        // Disable macOS press-and-hold character popup, so key repeat works in terminal.
        use objc2::msg_send;
        use objc2_foundation::{ns_string, NSUserDefaults};
        unsafe {
            let defaults = NSUserDefaults::standardUserDefaults();
            let key = ns_string!("ApplePressAndHoldEnabled");
            let _: () = msg_send![&defaults, setBool: false, forKey: key];
        }
    }

    hylla_app_lib::run();
    std::process::ExitCode::SUCCESS
}
