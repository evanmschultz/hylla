//! Workspace examples run under rustdoc, outside the nextest partitions.

pub fn run() -> anyhow::Result<()> {
    crate::run("cargo", &["test", "--doc", "--workspace"])
}
