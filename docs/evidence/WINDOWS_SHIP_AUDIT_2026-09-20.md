# Windows: what we ship, what we test

Read-only audit. 2026-09-20. No code changed.

## The short answer

We do not ship Windows.

We ship a **workflow that says** it builds Windows.

That workflow has **never run once**.

---

## 1. What the release workflow claims to build

File: `.github/workflows/release.yml`

Two Windows artifacts.

**A command-line binary.**
Job `cli`, lines 56-57.
Runner `windows-latest`, target `x86_64-pc-windows-msvc`.
Built with `dist build` (cargo-dist), line 81.

**A desktop app bundle.**
Job `tauri`, lines 133-134.
Runner `windows-latest`, default target.
Built with `tauri-apps/tauri-action@v0`, line 178.

Both attach to a **draft** GitHub release, for a human to publish.

## 2. Has it ever run? No.

`gh run list --workflow=release.yml` returns **zero rows**.

`git tag` returns **zero tags**. The workflow only fires on a `v*` tag push.

So: not one Windows binary has ever been produced, by anyone, ever.

### It would not even get past step one today

The CLI job runs `dist build`.
`dist` needs `[workspace.metadata.dist]` in a manifest.

That config **does not exist**. Not in the root `Cargo.toml`, not in any `.toml` in the tree,
and there is no `dist-workspace.toml`.

The workflow's own comment at lines 39-40 admits this is unverified:
> "ASSUMPTION (verify): cargo-dist is chosen and configured"

It never was.

### Two more things in that file are already dead

Line 15 points readers at `docs/DEPENDENCIES.md` for version pins.
**That file was deleted.**

Lines 76-77 and 174-175 are the pdfium bundling steps.
They are **comments only** — no actual step. pdfium is a native library we
must ship per-platform (`pdfium-render` is a real dependency, root `Cargo.toml:53`).
So even a successful build would likely ship a binary that cannot open a PDF.

## 3. Is any of it tested? No. Zero Windows jobs.

Confirmed by searching all of `.github/`. The word "windows" appears in
**three places only**, all inside `release.yml`. None in any CI file.

Every hosted job and its runner:

| Workflow | Job | Runner |
|---|---|---|
| ci.yml | changes | ubuntu |
| ci.yml | lint | ubuntu |
| ci.yml | test | ubuntu |
| ci.yml | frontend-static | ubuntu |
| ci.yml | tauri-suites | **macOS** |
| coverage.yml | coverage | ubuntu |

`xtask/src/ci_job.rs`, which holds the actual checks, contains **zero** mentions of Windows.

The repo's own note was right. Linux and macOS only.

## 4. FINDING: the command-line binary almost certainly does not compile

This is the most serious thing in this report.

**File:** `crates/hylla-harness/src/spawn.rs`

The function `signal_group` is defined **once**, at line 752, under `#[cfg(unix)]`.
There is no non-unix version of it. (Compare `tree_kill` right above it, at
lines 711-722 — that one *does* have both arms.)

But `signal_group` is **called at line 443 with no platform guard at all**:

```rust
if let Some(pgid) = pgid {
    signal_group(pgid, libc::SIGKILL);
}
```

Line 443 sits inside `impl SpawnEngine` (lines 304-542), which carries no `#[cfg]`.
The only four `#[cfg]` attributes in the whole file are at lines 711, 721, 752 and 847.

On a Windows build the function does not exist, so that line cannot resolve.
`libc::SIGKILL` is also not defined for the MSVC target.

**This crate is reached by the shipped binary.** The chain is:
`hylla-cli` → `hylla-runtime` (`crates/hylla-cli/Cargo.toml:41`) → `hylla-harness`
(`crates/hylla-runtime/Cargo.toml:20`).

The irony: the docstring at lines 718-720 says the harness *is* unix-only and the
`cfg(not(unix))` stub exists "only to keep the crate compiling". Whoever wrote that
guard missed the call site 270 lines above it.

**Honesty note — I could not execute this proof.**
I installed the Windows target and tried `cargo check -p hylla-harness --target x86_64-pc-windows-msvc`.
It died earlier, inside a C dependency (`aws-lc-sys`), because a Mac's `cc` has no `windows.h`.
So this finding is a **byte-level read, not an executed compile**. It needs a Windows box
or a Linux cross-container to close. I rate it near-certain, not proven.

## 5. What is Windows-specific in our code

**In the Rust workspace (the CLI and all Hylla crates): nothing.**
Zero `#[cfg(windows)]` / `target_os = "windows"` in `crates/`, `xtask/` or `mobile/`.
That is the point above — there is no Windows arm, only a broken assumption of Unix.

**In the forked terminal (`app/src-tauri/`): 91 platform-conditional sites across 18 files.**
All inherited from terax. All real machinery.

| File | Sites | What it does | What breaks silently if it regresses |
|---|---|---|---|
| `modules/workspace.rs` | 22 | WSL bridge: distro listing, UNC paths, `drvfs` conversion, UTF-16LE output decode; `resolve_path` has explicit windows/non-windows arms at 338/346 | WSL workspaces open the wrong directory, or silently open nothing |
| `modules/pty/shell_init.rs` | 20 | Shell choice `pwsh.exe` → `powershell.exe` → `cmd.exe` (lines 799-822, 1029-1052); injects `profile.ps1` for prompt markers | Prompt-boundary tracking (OSC 133) dies. Terminal still "works" but cwd tracking, command blocks and agent detection all go quiet |
| `modules/theme.rs` | 10 | Windows theme/accent integration | Wrong colors |
| `modules/pty/session.rs` | 8 | ConPTY spawn serialization (`SPAWN_LOCK`) and job-object teardown | Concurrent tab spawns leave one terminal with a dead output pipe. Looks like a hang, not an error |
| `modules/git/process.rs` | 7 | Windows git subprocess handling | Git panel fails or shows a console flash |
| `modules/proc/job.rs` | whole file | Job Object with `KILL_ON_JOB_CLOSE` — the only reliable way to kill a process tree on Windows | Every `npm run dev` started inside the terminal **survives the app closing**. Orphaned processes, forever, invisibly |
| `modules/shell/mod.rs` | 3 | One-shot command exec via PowerShell, `cmd.exe` special-case at line 325 | AI tool commands fail |
| `modules/lsp/{session,env,rss}.rs` | 5 | Language server spawn, PATH resolution, memory reporting | Language servers never start, or leak |
| `modules/{agent,fs,history,pty/mod,lib,main}.rs` | 16 | Assorted | Assorted |

The job object is the scariest one. It is invisible when working and invisible when broken —
you only find out when a user's machine is full of orphaned node processes.

## 6. The path question

Canonical form in the frontend is **forward slash**, converted at the boundary. That is stated
in `app/TERAX.md` and it is mostly honoured.

**Good — these convert correctly:**

- `src/modules/ai/lib/security.ts:150-179` — the secret-path deny-list. This one is genuinely
  hardened: converts backslashes first, strips the UNC `\\?\` prefix, strips the drive letter,
  strips NTFS alternate-data-stream suffixes (`.env:stream`), strips trailing dots and spaces
  (Windows opens `.env.` as `.env`). Someone thought hard about this. No leak here.
- `src/app/hooks/useWorkspaceSwitcher.ts:14` and `:45` — both convert `homeDir()` output.

**LEAK — `src/modules/terminal/block/BlockOverlay.tsx:33-38`:**

```ts
let cachedHome: string | null = null;
void homeDir().then((h) => { cachedHome = h.replace(/\/+$/, ""); })
```

It strips trailing slashes but **never converts backslashes**.
On Windows `homeDir()` returns `C:\Users\foo\`.

It is then compared at lines 76-77 against `p`, which arrives from OSC 7 in forward-slash form:

```ts
if (cachedHome && (p === cachedHome || p.startsWith(`${cachedHome}/`))) {
```

`C:/Users/foo/project` never starts with `C:\Users\foo`. The comparison silently always fails,
so the `~` home-shortening just never happens. **Cosmetic, but it is exactly the class of bug
described: invisible on a Mac, wrong on Windows, no error anywhere.**

**Lower-confidence, needs a Windows run to confirm — path IDs in the graph:**

`crates/hylla-ingest/src/walker.rs:144-152` builds node path IDs by stripping the artifact root
from the walked path, keeping whatever `camino::Utf8Path` produced. On Windows the OS walker
yields backslashes, so a node ID would read `src\lib.rs` instead of `src/lib.rs`.

Two consequences if so:

1. The **same repository gets different node IDs** depending on which OS ingested it.
   Path IDs are supposed to be the stable, shared-across-versions identity.
2. Import resolution assumes forward slashes and would silently stop matching:
   - `crates/hylla-ingest/src/resolve/mod.rs:357` — `strip_prefix("src/")`
   - `:365` — `stem.split('/')`
   - `:486` — `strip_prefix(&format!("{module}/"))`

   None of these error. They just find nothing, and cross-file edges quietly go missing.

I could not execute this. Marking it **UNVERIFIED** — it needs a real Windows ingest run.
It is moot while finding 4 stands, since the CLI cannot be built at all.

## 7. What a Windows CI job would cost

**Genuinely platform-independent — needs no second run:**

- `lint` — `fmt`, `clippy`, the guard tasks. Same answer on every OS. Skip it.
- `frontend-static` — `tsc` and `biome`. Pure TypeScript. Skip it.

**Worth running on Windows:**

- `test` — the workspace suite. This is where the value is.
- `tauri-suites` for `app/src-tauri` — where all 91 Windows cfg sites live.

**Rough order of what fails first:**

1. **The harness compile error** (finding 4). Blocks everything. Must be fixed first.
2. **`aws-lc-sys` needs NASM.** Our crypto backend is `aws-lc-rs` (`Cargo.lock:273-283, 4304`).
   AWS's own docs say the NASM assembler is required on Windows x86-64, with a
   `prebuilt-nasm` feature or `AWS_LC_SYS_PREBUILT_NASM=1` as fallback.
   (Source: aws-lc-rs docs, `book/src/requirements/windows.md` and `aws-lc-sys/README.md`.)
   The release workflow installs nothing and sets neither. GitHub's windows image may ship
   NASM already — **unverified, do not assume**.
3. **Language servers.** `.github/actions/language-servers` uses `shell: bash` throughout,
   which works on Windows runners via Git Bash. Likely portable, but every server
   (rust-analyzer, gopls, tsserver, basedpyright) needs a real check.
4. **libsql, tree-sitter, pdfium.** All C or native. All unverified on MSVC.

**Cost:** one new matrix entry in `ci.yml` is cheap to write. The expense is the
long tail of first-time native-build failures, which is real but finite, plus a
permanently slower CI (Windows runners bill at 2x minutes).

---

## 8. Recommendation

### Stop shipping Windows. Say so out loud. Put it on the roadmap.

**Not because Windows is not worth it.** Because we are not shipping it today —
we are shipping the *appearance* of shipping it, and that is worse than either
real option.

**The reasoning, in order:**

1. **There is nothing to keep.** "Keep shipping untested" is not on the table,
   because we have never shipped it. Zero tags, zero runs, zero artifacts.
   The choice is not *stop vs continue*. It is *start vs admit*.

2. **The workflow is decoration.** It cannot run: no cargo-dist config, no pdfium
   step, a dead doc reference, and a crate that will not compile for the target.
   Four independent failures. Nobody has ever looked at it.

3. **Adding a Windows job now buys a red build, not confidence.** It would go red
   immediately on finding 4, and stay red through the native-dependency tail.
   A permanently red job teaches everyone to ignore CI. That is a net loss.

4. **The forked terminal is the real Windows asset and it is not ours.** 91 cfg
   sites of ConPTY, job objects, WSL and PowerShell work — inherited from terax,
   written by people with Windows machines, never run by us. Claiming it as
   supported is claiming credit for untested inherited code.

### The three steps, in order

1. **Now — remove the two `windows-latest` matrix entries** from `release.yml`
   (lines 56-57 and 133-134). One small edit. Makes the file honest.
   While in there: the cargo-dist assumption, the missing pdfium steps and the
   dead `docs/DEPENDENCIES.md` reference all need fixing regardless of platform.

2. **Now — fix `spawn.rs:443` anyway.** Guard the call, or give `signal_group` a
   `cfg(not(unix))` no-op arm like `tree_kill` already has. It is a handful of lines.
   Leaving a known compile break in the tree is worse than the platform question.

3. **Roadmap — add Windows properly when someone can own it.** That means a real
   Windows machine, a `test` + `tauri-suites` matrix entry, and the path work in
   section 6 verified by execution rather than reading. Not before.

### What makes this a real decision instead of a default

Right now nobody chose to ship Windows. It is in the workflow because the
workflow was written optimistically and never executed. That is the actual
problem here, and it is the thing worth fixing whichever way the platform
question goes.

---

## Confidence

| Claim | Status |
|---|---|
| Release workflow declares two Windows artifacts | **Confirmed** — read the file |
| Zero runs, zero tags | **Confirmed** — `gh run list`, `git tag` |
| No cargo-dist config anywhere | **Confirmed** — searched all `.toml` |
| Zero Windows CI jobs | **Confirmed** — searched all of `.github/` and `ci_job.rs` |
| `spawn.rs:443` breaks the Windows build | **Near-certain, read only.** Cross-compile blocked by a C dependency on macOS |
| 91 Windows cfg sites in `app/src-tauri` | **Confirmed** — counted per file |
| `BlockOverlay.tsx` home-path leak | **Confirmed** — read both the write and the comparison |
| Graph path IDs use backslashes on Windows | **UNVERIFIED** — needs a Windows ingest run |
| NASM needed for `aws-lc-sys` on Windows | **Confirmed by vendor docs**; whether the GitHub runner image already has it is **unverified** |
