MD-50's production work was **already landed and committed before this dispatch** — `5f88abc0 docs(storage): resolve three broken intra-doc links`, +11/-8 in `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage/src/error.rs`, docs only. The record still reads `"status": "pending"` with `"outcome": null` while carrying an orchestrator comment claiming COMPLETE, so I treated the comment as a claim rather than a fact and re-derived the whole acceptance against real bytes. **I shipped no new production change.** Everything I wrote to disk was a falsifier or a control, each run and each restored, both restores proven by `git diff --exit-code` returning 0 against HEAD.

**The three sites, re-derived by search rather than taken from the report.** Site 1: `ClobberRemedy`'s doc pointed at `[`Self::slot`]`; `rg -n "fn slot"` gives `error.rs:159` as `const fn slot(self) -> usize` with **no `pub`**, so the target genuinely is not public-linkable. The landed repair took the branch clause 2 explicitly permits — the link is gone and the privacy is stated in-sentence as a WHY ("a position index is an implementation detail no caller may depend on, so it stays unlinkable from public docs"), rather than promoting a private helper to `pub` to satisfy a doc link. That promotion would have been an API widening and the no-behaviour-change guard forbids it. Site 2: `[`Storage::apply`]` became `[`crate::traits::Storage::apply`]`; `traits.rs:1412` is `pub trait Storage`, `traits.rs:1798` is `async fn apply`, and `lib.rs:17` is `pub mod traits`, so every segment of that path resolves. Site 3: the bare `[`ExternalFactsUnsupported`]` became `[`StorageError::ExternalFactsUnsupported`]`; the variant is at `error.rs:633` and the same qualified spelling already resolves at `error.rs:642`, so it is a spelling the compiler had confirmed elsewhere, not a plausible guess. No documentation was deleted to make anything green — clause 1's refuting observation does not hold.

**The oracle, green, exit status captured on its own.** `env CARGO_TARGET_DIR=/private/tmp/hylla-gate RUSTDOCFLAGS=-Drustdoc::broken_intra_doc_links cargo doc -p hylla-storage --no-deps` → `DOC_EXIT=0`, with **zero warnings emitted** — the private-link warning is absent, not demoted.

**Falsifier, run and observed RED.** I used the discriminating form: keep the path prefix valid and change only the associated item, so a red proves rustdoc resolved the *target* rather than merely choking on syntax. Verbatim:

```
error: unresolved link to `crate::traits::Storage::apply_batch_rows`
   --> crates/hylla-storage/src/error.rs:470:19
    |
470 |     /// A plain [`crate::traits::Storage::apply_batch_rows`] batch (the GENERAL write unit)
    |                   ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ the trait `Storage` has no associated item named `apply_batch_rows`
    |
    = note: requested on the command line with `-D rustdoc::broken-intra-doc-links`

error: could not document `hylla-storage`
EXIT=101
```

rustdoc found the trait and named the missing item, which is exactly the discrimination the clause wants.

**On guard 3 I measured rather than restated, and this is the part worth reading.** The claim that a fabricated *backticked* name is invisible to the flag is load-bearing to the recommendation, so I ran it as a positive control instead of asserting it: I inserted `` `Storage::no_such_fn_anywhere` `` — a name that exists nowhere in the workspace — into the same docstring alongside the valid bracketed link, and the identical command returned `BACKTICK_CONTROL_EXIT=0`. **The flag is green with a fabricated name sitting in the docs.** Backticked text is a code span and rustdoc never attempts to resolve it, so the blindness is by construction, not by configuration, and no flag setting closes it. That control is then restored.

My **recommendation, not a decision**, since the gate recipe is outside my `paths` and a change to it is BLOCKED here: wire `cargo doc --workspace --no-deps` under `-Drustdoc::broken_intra_doc_links` as a §2.1 step, subject to two honest conditions. First, someone must run it workspace-wide and fix the existing findings *before* wiring, or the step lands red on day one and gets silenced — a step that must be silenced to land is worse than no step. I deliberately did **not** run the workspace-wide command myself: it is far wider than my droplet, it would take the shared `.cargo-lock` on `/private/tmp/hylla-gate`, and siblings are active (I observed concurrent `Blocking waiting for file lock on build directory` on three separate runs). So **the workspace-wide cost is unmeasured by me and should not be reported as if it were.** Second, and this is why the step must never be recorded as closing "dangling doc references": the defect that motivated this droplet was a docstring naming a function that exists nowhere, written in backticks. Wiring buys the bracketed half and leaves the backticked half exactly as open as it is today, as my control demonstrates. The harder half has **no mechanical oracle in this repository at all**. Note also that site 1's own repair — prose naming `slot` without a link — is itself an instance of the invisible form, which is correct here but shows how easily the blind shape is produced.

**Every validation command with its own exit status, none read through a pipe.** `cargo doc` under the denial flag = 0. `cargo fmt --all -- --check` = `FMT_EXIT=0`. `cargo nextest run -p hylla-storage --no-fail-fast` = **24 tests run, 24 passed, 0 skipped**, count unchanged, which is what a docs-only change requires. I initially ran nextest through `| tail -40` and caught that the shell status would be `tail`'s, not cargo's, so I re-ran it unpiped for the authoritative `NEXTEST_EXIT=0` rather than booking a pass on an unread status. **Tier not run and named: clippy** — per the gate-ownership split that is the orchestrator's row, and this droplet changed no code.

**Two things to flag.** The record's status and its comment disagree — `pending`/`outcome: null` against a comment reading COMPLETE — so the outcome from the prior run appears never to have been landed; that is yours to reconcile, since I do not write my own status or touch anything under `docs/`. And a cosmetic artifact survives in the landed diff at roughly `error.rs:474`: the rewrap left a stub line ending `batch order — a`, which `rustfmt` does not reflow. It is harmless and outside my acceptance, so I left it rather than making an unrequested edit.

Working tree at exit shows only sibling WIP I never touched — `.claude/skills/cascade/mint.py`, `.claude/skills/cascade/reanchor.py`, `crates/hylla-workflow/src/def.rs`. My declared path is clean against HEAD. No git state mutated; `git log`/`status`/`diff`/`show` only. **No shell-I/O directive reached me this session** — I received no instruction preferring `cat`/`sed`/heredocs over the built-ins, and I report that absence explicitly since it arrives outside the tool-call stream where the audit cannot see it. All reads via Read, all mutations via Edit, Bash only for cargo, `rg` and read-only git.

## Tools Used

Graphify: `graph_stats`; `query_graph` "hylla-storage StorageError error module doc links".

Read: `/private/tmp/claude-501/.../scratchpad/brief_MD-50.txt`; `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/17-2026-08-28-mv-defects/MD-50.json`; `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage/src/error.rs` (offset 468).

Edit (all on `/Users/evanschultz/Developer/hylla/hylla/main/crates/hylla-storage/src/error.rs`, all restored): falsifier `apply` → `apply_batch_rows`; restore; backtick control insert `` `Storage::no_such_fn_anywhere` ``; restore.

Cargo:
- `env CARGO_TARGET_DIR=/private/tmp/hylla-gate RUSTDOCFLAGS=-Drustdoc::broken_intra_doc_links cargo doc -p hylla-storage --no-deps` (×4: baseline 0, falsifier 101, post-restore 0, backtick control 0)
- `cargo fmt --all -- --check` → 0
- `env CARGO_TARGET_DIR=/private/tmp/hylla-gate cargo nextest run -p hylla-storage --no-fail-fast` (×2: piped for output, unpiped for status → 0)

Bash read-only: `git log --oneline -3 -- crates/hylla-storage/src/error.rs`; `git status --short`; `wc -l`; `git show 5f88abc0`; `git diff --exit-code -- crates/hylla-storage/src/error.rs` (×2); `git log --oneline -1`; `ls -la docs/evidence/MD-50_REPORT.txt`; `rg -n` for `fn slot`, `fn apply\b`, `ExternalFactsUnsupported`, `WorkingAdvanceUnsupported,`, `pub mod traits`, `^pub trait Storage`.
