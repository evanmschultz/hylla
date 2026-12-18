---
name: heavy-runs
description: Use before you send a heavy run (a cargo build, check, test, clippy or doc, a Tauri build, a suite, a simulator, knip, a vitest folder run, a ci-job): the commands of the two routes, reading a run's output, and the build folders and caps.
---

# heavy-runs

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

The two routes for heavy runs on this Mac and the build folders they use. When a run is heavy, which route, and what to do at a refusal: AGENTS.md "This Mac: build folders and heavy runs".

## heavy: route 1, the run service

The run service is one program, `heavy serve`, that the developer starts in a Ghostty window with `sh /Volumes/HyllaBuild/serve.sh`. Its own files (its program, logs, grants, locks and `serve.sh`) live on `/Volumes/HyllaBuild`. Send a run like this, from anywhere:
`/Volumes/HyllaBuild/heavy-bin/heavy run --key <short word> --checkout <absolute path of your lane> -- cargo <...> --locked <...>`
- The service knows a lane by the folder `--checkout` names: any worktree of this repository may send, with no name and no credential. `--holder <your session name>` is a label only. Only an operator job reads a credential.
- `--key` is one short plain word of your choice. The key and the client path: AGENTS.md "Heavy runs".
- The run builds in your lane's own build folder, as a plain cargo would. Its whole output is in `/Volumes/HyllaBuild/heavy-queue/runs/<run id>/output.log`. Read it with the Read tool. `heavy: <id> ok exit 0` or `failed exit N` is the end line. The service removes a run's folder 48 hours after the run ended, and its output sooner when the run folders pass 1 GiB.

## heavy: route 2, the two locks

Route 2 runs two at a time, on the locks `/Volumes/HyllaBuild/fable-heavy-1.lock` and `fable-heavy-2.lock`; `cargo xtask heavy-run --status` says who holds each. It needs `.hylla/heavy-run.toml` with `lock_root = "/Volumes/HyllaBuild"` in the checkout; worktrunk copies that file into a new lane from the main checkout. Start it with `cargo xtask heavy-run --holder <your session name> --wait -- <program>`. Use it for nothing the service takes. Who takes an old lock by hand: AGENTS.md "Heavy runs".

## heavy: build folders and caps

The session's environment holds `CASCADE_SCRATCH_ROOT=/Volumes/HyllaBuild`, and `hylla-build` is on the path (`~/.cargo/bin/hylla-build`): the hooks need both.

A worktree's worktrunk hook claims and marks `/Volumes/Theseus/hylla-build-wt-<name>` (a lane on the two older volumes: `/Volumes/HyllaBuild/hylla-build-wt-<name>`) and writes it into the worktree's `.hylla/cargo-build.toml`. Cargo makes the `-tauri` and `-mobile` siblings on first build, unmarked. Removing the worktree deletes only a build folder that carries its owner marker. The main checkout builds in `hylla-build-main` and has no `jobs` cap.

The caps of a run in a lane: cargo compiles by `jobs = 6` in the worktree's `.hylla/cargo-build.toml`; `cargo nextest run` takes 6 threads by its default profile; vitest takes 4 workers by its config, and `XTASK_VITEST_WORKERS` changes that. Incremental compilation: AGENTS.md "Build folders". With it off, a second lane built the same tests in half the time of the first (card 8ee84ee2-bff2-4f33-a49f-a961204633b9).

## heavy: a test in doubt, run here first

This never starts the Hylla app, a test copy of it or a Tauri test suite: the shared rule "tests without the app".

The limits: AGENTS.md "Heavy runs". The aim is a hosted run that is green the first time: mainly a macOS-specific test of a big, uncertain change, such as a session hand-over, where the new daemon takes over the processes the old one owned.
1. Run only the tests of the crate in doubt through the run service: `cargo nextest run --locked -p <crate>`, or one named test.
2. Say on the piece's card that you ran it and why, so that we can count how often we need it.
This Mac's load and space are first for builds and for the tests builders run.
