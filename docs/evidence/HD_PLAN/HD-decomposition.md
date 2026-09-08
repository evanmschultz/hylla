VERDICT: DECOMPOSED · node HD · 10 children minted · 3 owed `unknowns` edits in HD-A/HD-B/HD-C comments · full rationale in HD.json comment

Tree (`/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/`):

| id | kind | lane / narrowest command | blocked_by |
|---|---|---|---|
| HD-S1, HD-S2 | build | `-p hylla-settings` | —, S1 |
| HD-AU1, HD-AU2 | build | `-p hylla-audit` | —, AU1 |
| HD-FE | build | `env -C app pnpm vitest run …` (no cargo) | — |
| HD-D1 | build | prose read (no cargo) | — |
| HD-C | plan | `-p hylla-harness` | AU2 |
| HD-B | plan | `-p hylla-harness` | C |
| HD-A | plan | `-p hylla-harness` + `-p hylla-runtime` | B, S2, AU2 |
| HD-D2 | build | prose read | A, D1 |

Ordering derived from manifests, not intent: `crates/hylla-harness/Cargo.toml:15-42` has no `hylla-settings` edge and `crates/hylla-settings/Cargo.toml:14` has only `hylla-config` — disjoint closures, so lanes 1 and 3 run concurrently. `hylla-audit` IS in the harness closure, so HD-AU must precede the harness lane. The harness lane is serial on FILES, not just crate: HD-C owns `workflow.rs:350-356` + `adapters/mod.rs` support, HD-B removes `claude.rs:94-108` / `omp.rs:133-140`, HD-A replaces `claude.rs:33-38` / `omp.rs:46-79` / `codex.rs:200-204` and adds an `AgentRoute` field at `workflow.rs:87-131`.

Four residuals placed: dead `MissingMcpSeed` → HD-C clause 3 (oracle must drive the production path; the adapter unit test already passes while the behaviour cannot occur); FE null seed → HD-FE; cwd containment → HD-C clause 1 generalized (`adapters/mod.rs:337-340` returns `profile.cwd` verbatim, `omp.rs:110-121` refuses); audit-row record of an empty deny set → HD-AU2 (storage discrimination) + HD-A clause 5 (the write).

One choice made rather than flagged: deny set declared as a REFERENCE to a `packaging/` asset, nullable, no SQL DEFAULT — grounded in DL-304(b) and the `base_policy_ref` precedent at `crates/hylla-runtime/src/routes.rs:120-131` plus `migrate.rs:513-520`. Placeholders need no settings/FE change: `argv` is already stored as declared (DL-289).

Three forks escalated, not picked — refuse-vs-merge for declared `mcp_seed`/`config_dir` against the minted lagom seed; whether `{prompt}` joins the placeholder vocabulary (would double-append); how a name-list deny set translates onto codex, which has no name list.

Checker: `problems=9`, all orchestrator-owned (8 missing plan-QA twins, absent seal). `advisories=2`, both answered by reading them.

REFUSAL REPORT: no shell-read/heredoc-write instruction was delivered to me this session. Zero git commands; no production file touched; all writes via `node.py`.

---

Hook is report-only and post-completion; nothing regressed.

**Cascade 39 (mine):** `nodes=11 problems=9 advisories=6` — identical to my own final `check_nodes.py` run. All 9 FAILs are orchestrator-owned (8 missing plan-QA twins on HD/HD-A/HD-B/HD-C, plus the absent seal). The advisory count rose 2 → 6 because the three `OWED NON-WRITABLE FIELD EDIT` comments I appended each raise their own advisory — that is the mechanism working as `FORMAT.md:189-195` specifies, not a defect.

**Cascades 37 and 38 appear only because I READ one file in each** (`PG-SEAL.json`, `DG-2.json`) as format precedent. I wrote nothing to either directory — the hook scopes by touched directory, not by write. Their RED is pre-existing state:

- `37-2026-09-07-prompt-groups`: `PG-SEAL` is `complete` while 18 blockers are `pending` with no outcome. That is the DL-212 barrier lifted over unrun twins — a real finding, but it belongs to whoever owns cascade 37, and `PG-SEAL.json`'s own comment records the DL-237/DL-265/DL-287 exit and states RED is expected by construction under DL-280.
- `38-2026-09-08-dogfood-assembly`: unexamined by me beyond `DG-2.json`.

No action taken on either — outside my write scope and outside this cascade.

VERDICT: DECOMPOSED · node HD · 10 children minted · 3 owed `unknowns` edits in HD-A/HD-B/HD-C comments · cascade 39 checker state unchanged and orchestrator-owned

---

Cascade 39 unchanged: `nodes=11 problems=9 advisories=6`, all 9 orchestrator-owned (8 plan-QA twins, 1 seal). No further work of mine is pending.

Cascade 37's count moved 124 → 122 between the two hook firings. Not mine — I have made no write outside `docs/cascades/39-*` this session; another agent is editing 37 concurrently. Cascades 37/38 appear in the hook only because I read one record from each as format precedent.

Nothing to act on. Work is complete.

VERDICT: DECOMPOSED · node HD · 10 children minted · 3 owed `unknowns` edits recorded as `OWED NON-WRITABLE FIELD EDIT` comments on HD-A/HD-B/HD-C · full decomposition and ordering rationale in the HD.json comment at `/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/39-2026-09-08-harness-declaration/HD.json`