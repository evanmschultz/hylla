#[cfg(unix)]
fn main() -> std::process::ExitCode {
    hylla_sessions::serve::main_from(std::env::args_os())
}

#[cfg(not(unix))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("hylla-sessions serves on a unix socket, which this platform does not have")
}
