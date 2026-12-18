---
name: heavy-runs
description: Use before you send a heavy run (a cargo build, check, test, clippy or doc, a Tauri build, a suite, a simulator, knip, a vitest folder run, a ci-job): the commands of the two routes, reading a run's output, and the build folders and caps.
---

# heavy-runs

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

The two routes for heavy runs on this Mac and the build folders they use. What is heavy: AGENTS.md "This Mac".

## heavy: route 1, the run service

The run service is one program, `heavy serve`, that the developer starts in a Ghostty window with `sh /Volumes/HyllaBuild/serve.sh`. Its own files (its program, logs, grants, locks and `serve.sh`) live on `/Volumes/HyllaBuild`. Send a run like this, from anywhere:
`/Volumes/HyllaBuild/heavy-bin/heavy run --key <short word> --checkout <absolute path of your lane> -- cargo <...> --locked <...>`
- The service knows a lane by the folder `--checkout` names: any worktree of this repository may send, with no name and no credential. `--holder <your session name>` is a label only. Only an operator job reads a credential.
- A new run gets a new `--key`; its form is in AGENTS.md "This Mac". Only the developer restarts the service: a restart loses the run in flight. Write the client path out, never a variable.
- `queued` or `held` longer than ten minutes: tell orch on the run service card, with the reason line. A hold is never a reason to use route 2.
- The run builds in your lane's own build folder, as a plain cargo would. Its whole output is in `/Volumes/HyllaBuild/heavy-queue/runs/<run id>/output.log`. Read it with the Read tool. `heavy: <id> ok exit 0` or `failed exit N` is the end line. The service removes a run's folder 48 hours after the run ended, and its output sooner when the run folders pass 1 GiB.

## heavy: route 2, the two locks

Route 2 runs two at a time, on the locks `/Volumes/HyllaBuild/fable-heavy-1.lock` and `fable-heavy-2.lock`; `cargo xtask heavy-run --status` says who holds each. It needs `.hylla/heavy-run.toml` with `lock_root = "/Volumes/HyllaBuild"` in the checkout; worktrunk copies that file into a new lane from the main checkout. Start it with `cargo xtask heavy-run --holder <your session name> --wait -- <program>`. Use it only for what the service does not take: `cargo xtask ci-job ...`, Playwright, knip, a Tauri build, and a cargo call the service refused for a flag. While the service is closed, use route 2 for everything: orch's newest "closed" or "open" line on the run service card says which. Only orch takes a lock by hand, and frees it only after reading its own name there.

## heavy: build folders and caps

The session's environment holds `CASCADE_SCRATCH_ROOT=/Volumes/HyllaBuild`, and `hylla-build` is on the path (`~/.cargo/bin/hylla-build`): the hooks need both.

A worktree's worktrunk hook claims and marks `/Volumes/Theseus/hylla-build-wt-<name>` (a lane on the two older volumes: `/Volumes/HyllaBuild/hylla-build-wt-<name>`) and writes it into the worktree's `.hylla/cargo-build.toml`. Cargo makes the `-tauri` and `-mobile` siblings on first build, unmarked. Removing the worktree deletes only a build folder that carries its owner marker. The main checkout builds in `hylla-build-main` and has no `jobs` cap.

The caps of a run in a lane: cargo compiles by `jobs = 6` in the worktree's `.hylla/cargo-build.toml`; `cargo nextest run` takes 6 threads by its default profile; vitest takes 4 workers by its config, and `XTASK_VITEST_WORKERS` changes that. Never pass vitest `--maxWorkers`, and never make the file `.hylla/gate-checkout`: it gives a checkout every core. Incremental compilation is off in every checkout (`[build] incremental = false` in `.cargo/config.toml`); our crates come from the shared compile cache (sccache). Never turn it on for a lane.

## heavy: a test in doubt, run here first

This never starts the Hylla app, a test copy of it or a Tauri test suite: the shared rule "tests without the app".

Run one seldom: only the crate in doubt, never a whole-workspace or gate round. The builder or its orch decides. A green run here never replaces the hosted check. The aim is a hosted run that is green the first time: mainly a macOS-specific test of a big, uncertain change, such as a session hand-over, where the new daemon takes over the processes the old one owned.
1. Run only the tests of the crate in doubt through the run service: `cargo nextest run --locked -p <crate>`, or one named test.
2. Say on the piece's card that you ran it and why, so that we can count how often we need it.
This Mac's load and space are first for builds and for the tests builders run.
