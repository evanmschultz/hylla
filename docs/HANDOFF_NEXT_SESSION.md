# HANDOFF — next session (rewritten 2026-07-14 EOD, W9+G14 group COMPLETE)

> THE resume doc. Method (HYLLA.md HARD RULES): Workflow-tool orchestration, adversarial QA pairs
> (proof ∥ sol/xhigh-falsification — codex `gpt-5.6-sol` piped the scoped diff, wrapper verifies
> every finding), orchestrator-only git, graphify-first, isolated-agent + audit rulings,
> workspace-nextest before EVERY push. Decision trail = `docs/MVP_DECISIONS_LOG.md` (DL-1..39).
> Residual ledger = `docs/DEFERRED.md` (WG1-WG10 new). Everything below is PUSHED to origin/main.

## 0. STANDING DIRECTIVES

- **Ultracode to MVP feature-complete; stop only for serious architectural/concept questions; log
  every decision; push per green group (DL-24).**
- **Dispatch tiers (dev-ruled 2026-07-14): codex gpt-5.6-{luna,terra,sol} + claude {opus,fable}
  ONLY. NO sonnet/haiku except trivia (one-line commit messages).** Sol/xhigh = planner + RISKY
  falsification lens (`git diff -- <scope> | codex exec -m gpt-5.6-sol -c
  model_reasoning_effort=xhigh -s read-only --skip-git-repo-check -C <repo> '<brief>' -`).
- **Codex auth = BYO-auth OR key**: subscription auth.json seeding into rundir CODEX_HOME shipped
  (W9-B); MCPs always available to agents, amount decided by user+orch via lagom through
  workflows.

## 1. DONE this session (all pushed, all adversarially green; full text DL-37..39)

- **CI fixed for real**: coverage → own workflow `coverage.yml` (concurrency starvation bug found
  by sol pre-fire), nextest global-timeout 20m, cold coverage validated green. Killpg-era hangs
  closed. Lesson enforced: per-crate green ≠ push-safe — workspace nextest before every push.
- **W9 COMPLETE (A–G)**: bounded teardown · SpawnCredentials (subscription+key) · spawn authority
  + audit events · inline-JS conditionals + hook-seed cache identity (def schema v2) ·
  **production WorkflowAgentSpawner** (fenced inputs, promotion-before-return, retained-evidence
  legs) · golden DAG + SIGKILL byte-replay · **live bridge e2e 5/5 PASS on real binaries**
  (claude/codex/omp isolation + spawner→audit.db→GC under polluted HOME) + classify_exit honesty.
- **G14 A/B/D COMPLETE**: authority contract (AuthorityClass on all 28 registry entries,
  version_pin/version_range, 7 stable error tags, bound serve) · temporally bounded reads across
  ALL 11 live R/RProjection tools with per-family leak tests + registry-driven conformance sweep
  + zero-data bound-server e2e · lagom overlay compiler (live-schema pins, @LATEST mint-reject,
  verify vs persisted MintRecord). G14-C (write-band) re-sequenced behind G7 → GDD group.
- Gates at close: `cargo xtask ci` ALL GREEN · coverage 94.63% line / 93.84% region · workspace
  1445/1445 (12 env-gated skips) · CI green · binary 33.1MiB (WG9 — over ≤30 budget, needs dev
  ruling; xtask size gate = Q3 still unbuilt).

## 2. REMAINING to MVP feature-complete (dispatch order)

1. **W1b finish**: workflow_defs stored as opaque JSON in settings.db — add deserialize/validate
   vs WorkflowDefinition (schema v2!) + schemars. Then **FE5 kanban** (event stream exists, W4).
2. **Group 3 — weights** (deck DL-33, port-race now clear): SERIAL Wt1 veracity → Wt2a
   external_facts → Wt3 activation → Wt2b/Wt2c/Wt4 (∥). Wt5 TrustRank stays EG1-deferred.
3. **Group 4 — Sk1 rename** (debrief→skill, ATOMIC first of MCP-name work) → **Track S** S1–S4
   (tier-2 static substrate — "the point of Hylla for code").
4. **Group 5 — GDD**: G7 mode-2 legs → **G14-C** (write pins/CAS/working-band + shadow session
   identity) → V3b/G13 `hylla_gdd_commit` (Storage handle on HyllaServer; promote_working is
   built+tested) → G6/G9 → G12 (no-builtin-file-tools enforcement e2e = the dogfood PROOF) →
   CR1–3 crash recovery → WG1 root-cause (evict closes incident edge windows).
5. **Group 6 — wave-3/4**: E4 embeddings-at-creation (+WG6 vector snapshot columns), E6→E8
   concepts, Playwright@scale, fusion blind eval, cargo-fuzz (AF1), Q3 size gate + WG9 ruling,
   Q4 feature matrix, /code-review ultra.
6. **Codex agent tiers through the product (Option A)**: route luna/terra/sol dispatches through
   hylla-harness codex adapter profiles (subscription auth shipped; #24135 approval_policy
   behavior must be empirically verified when wiring MCP-bearing codex agents).

## 3. FULL DOGFOOD status (agents edit ONLY through Hylla)

Bridge = DONE + live-proven (W9-E/G). Read authority = DONE (G14-B). Remaining blockers:
**V3b/G13** (`hylla_gdd_commit` MCP tool — the commit leg; storage primitive ready) → **G14-C**
(write-band enforcement, behind G7) → **G12** (deny-builtin-tools e2e proof). That's the critical
path; everything else is polish. Workflow orchestration dogfood (Hylla running its own build
agents) additionally wants W1b + FE5 + the codex-tier routing (§2.6).

## 4. Standing gotchas (new this session)

- Builders misuse `blocked` for non-blocking notes → check before treating a unit as blocked
  (B4d did this; QA pair had to be re-run separately).
- Builder scope-budget blocks are GOOD (B4, G14-B) — ratify the proposed re-split, serialize
  same-crate sub-units (fmt/gate contention makes parallel same-crate builders poison each
  other's gates).
- Wire-contract changes MUST sweep workspace callers in-unit (hylla-cli/fe-api/app call tools by
  wire shape); workspace nextest before push, always.
- sol falsifier stdin quirk: trailing `-` arg errors on some invocations; retry without it. A
  sol run may also return no verdict (dumped files) — wrapper must set codex_ran honestly and
  attack on its own.
- graphify MCP tools were NOT loaded in this session's env — agents used graph.json + CLI
  fallback; check MCP config if you expect live graphify tools.

## 5. Env / process notes

- Live during session (GONE next session): docker volumes persist (`hylla-lin-*`). devserver/vite
  not started this session. Nightly coverage cron 03:00 UTC now isolated in coverage.yml.
- Single-line Bash only · no wall-clock estimates · orchestrator-only git · graphify refresh via
  post-commit hook (verify mtime if in doubt) · memory index at
  `~/.claude/projects/<encoded>/memory/MEMORY.md` (new: tier ruling, codex auth ruling, CI
  process lesson).
