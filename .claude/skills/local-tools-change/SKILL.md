---
name: local-tools-change
description: Use before you change, verify, merge or install the local tools in the main checkout's tools/ folder (lane, hylla-build).
---

# local-tools-change

Type: skill. This file is its only home: edit it here. It grants no authority; the shared
constitution and your role's limits still apply.

How a change to the local tools (`lane`, `hylla-build`) moves from a clone to an install. They live in the main checkout's `tools/`, a git repository of its own that the main repository ignores, so GitHub never sees it. Each tool has its own version, apart from the app's. `tools/README.md` holds the shared facts and the install.

## local-tools: the five steps

1. The builder clones `tools/` into its session scratchpad, commits on a branch there with plain `git`, and names the clone's path and branch on the card. Its clone sets `CARGO_TARGET_DIR` to `/Volumes/Theseus/hylla-build-tools/clones/<builder>`. How it tests the clone: `tools/README.md`, "Testing a clone".
2. A verifier reads the branch with `/code-review`. A change that signals processes or changes a stored format waits for that read before step 3.
3. The orch that owns the standing tooling duty row fetches the branch into `tools/` and merges it with `--ff-only`.
4. That orch runs, from the main checkout, `cargo xtask heavy-run --holder <its name> --wait -- sh tools/install.sh` (route 2: the run service takes no checkout of another repository, and `tools/` is one), and posts the install's last lines on the card.
5. After a good install the builder removes its clone, and that orch removes the clone's build folder. After a failed one nothing is installed; `tools/` keeps the merged commit, and the builder fixes forward on a new branch. That orch puts a bad install back with `sh tools/install.sh --rollback`.

## local-tools: build folders

`tools/` builds in `/Volumes/Theseus/hylla-build-tools`, set in `tools/.cargo/config.toml`. Each install builds in a new folder, `/Volumes/Theseus/hylla-tools-install.*`, which the install script removes when it ends. (cards fc97ba5c-5998-4e83-a8dc-2d6f55bddb7e, 59cd7632-492a-4fb0-9fb7-6abcb3aa2ca3)
