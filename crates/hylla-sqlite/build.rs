use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn main() {
    // No rerun-if-changed narrowing: Cargo must recheck identity on every build,
    // including edits outside this crate and changes to a worktree's HEAD.
    let commit = git(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".to_owned());
    let clean = git(&["status", "--porcelain", "--untracked-files=normal"])
        .is_some_and(|status| status.is_empty());
    let profile = std::env::var("PROFILE").expect("Cargo supplies PROFILE");
    println!("cargo:rustc-env=HYLLA_BUILD_COMMIT={commit}");
    println!("cargo:rustc-env=HYLLA_BUILD_PROFILE={profile}");
    println!(
        "cargo:rustc-env=HYLLA_BUILD_DIRTY={}",
        if clean { "clean" } else { "dirty" }
    );
}
