//! The `hylla` binary: [`hylla_cli::host::main_with`] over this process's arguments.

fn main() -> std::process::ExitCode {
    hylla_cli::host::main_with(std::env::args_os().collect())
}
