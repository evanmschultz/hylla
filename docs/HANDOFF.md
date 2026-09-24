# HANDOFF — current state only

> **THIS FILE HOLDS ONLY WHAT NOTHING ELSE HOLDS.** State that is derivable lives where it is derived:
> what exists and what calls what → `graphify query` then read the bytes (HYLLA.md §7) · what is
> planned or in flight → §0-START below (work runs as Claude Code workflows, DL-348 items 17-18) ·
> follow-ups → `docs/evidence/FOLLOWUPS_2026-09-18.md` · what landed → `git log`.
> Ratified intent resolves by DL NUMBER in `docs/MVP_DECISIONS_LOG.md`; normative detail is `SPEC.md`;
> process and execution authority are both `HYLLA.md`. Cascade is RETIRED (DL-355): its methodology
> doc and personas are DELETED and live only in git history.
>
> **A fact copied into this file starts rotting the moment it is written**, and a stale copy tells
> agents that finished work is unbuilt. If you find yourself adding a status, a count, a line number
> or a test name here, it belongs in a record or in the code, not here.

## 0-START — READ FIRST

> **THE PATH, AND WHAT THE DEVELOPER HAS ALREADY SAID. Read these three before planning anything.**
> 1. `docs/evidence/MVP_OWED_MAP_2026-09-21.md` — the measured MVP owed map and its parallel waves.
>    Its track A — the near-term goal — ends at **K-f: the orchestrator and the developer exchange a
>    question and answer over Hylla's own kanban, with every call in audit.db.** That is the dogfood
>    proof the killed workflows were driving toward.
> 2. `docs/evidence/RECOVERY_OWED_AND_QUESTIONS_2026-09-22.md` — everything the API-error kills left
>    owed, stranded or lost, and every open developer question, with a recommendation each. Its Q2,
>    Q3, Q5 and Q6 are partly answered by DL-360; read DL-360 first.
> 3. `docs/MVP_DECISIONS_LOG.md` **DL-360 through DL-364** — his rulings of 2026-09-22/23, quoting him
>    where marked: agent defaults, scoped settings components, concept weighting, code-first priority,
>    the lagom paper (360); terminal ownership, settings.db only, no TOML (361); the phone and child
>    apps keep their own settings (362); stock SQLite only before MVP (363); model and effort per
>    agent, read-only agents on Sonnet, premise check first, no home-grown orchestration (364).
> 4. `docs/evidence/LANE_STATE_2026-09-23.md` — **WHAT EVERY OPEN LANE HOLDS AND OWES.** ~40 lanes
>    carry uncommitted, mostly UNREVIEWED work, stopped mid-flight by a usage limit. Resume from
>    there, not from a fresh plan.
> 5. `docs/evidence/QUEUE_2026-09-23.md` — **THE ORDER OF WORK, developer-approved 2026-09-23.** One
>    lane at a time: unblockers, then mobile and stable proven working, then the near-finished backend
>    lanes, then the rest. Each lane resumes with a cheap read-only check of what is already in it.
>
> Status words in 1, 2, 4 and 5 are state at the SHA each names; re-derive from git before dispatch.

Derived at `101a7cf0`. Re-derive before acting: commits with `git show`, foundation state with
`cargo xtask foundation`, rulings by DL number. Rulings governing this section: DL-348 (founding ingest
model, phone is Hylla, work moves onto Hylla's kanban), DL-349 (phone is the full app, encrypted link,
harness-based AI), DL-350 (scratch reclaims itself, link hardening, Face ID, QR pairing, no phone chrome
on the desktop). Model and effort: HYLLA §4, DL-364, DL-367.

### 1. How work runs

- **Claude Code workflows, and CASCADE IS RETIRED** (DL-348 item 17, dev-ruled again 2026-09-21).
  The `cas_*` personas are DELETED — `.claude/agents/` is gone. Do not recreate one, do not name one
  in `agentType`, and do not carry cascade vocabulary into a brief: no lenses, no falsification twins,
  no verdict tokens, no BLOCKING grades, no node records. Ask in plain words and say what evidence you
  expect back. **The cascade SKILL is DELETED too — `/cascade` cannot be invoked.** Its history stays
  in git (`git show <sha>:.claude/skills/cascade/<file>` still reads any of it); only the working tree
  lost it. The living tooling moved to `.claude/tools/`. `docs/cascades/` records are not the tracker.
  Target tracker = Hylla's own kanban over MCP (DL-348 item 18) — built, not yet driving the process.
  **NEAR-TERM MVP GOAL: orchestration runs THROUGH Hylla.** Orchestrators log and communicate over
  Hylla's kanban via Hylla MCP, isolated by lagom and git branches. Prove it first between one
  orchestrator and the developer once kanban works right, then extend. Until then work runs as one
  orchestrating session running Claude Code workflows, one lane per workflow; agents inside a workflow
  share its checkout and its test target, and are sequenced so they never edit the same files at once.
  **No temporary tooling is built to imitate Hylla's orchestration** — Hylla is the tool.
- **Landing a finished lane = `.claude/tools/land.py`** (`66e1b0c0`, `fd2f457f`). One sequence:
  commit → `merge --no-ff` → delete worktree AND branch. It REFUSES rather than guesses — nothing to
  commit, a rustfmt-dirty lane, main holding uncommitted changes to a path the lane also touches (the
  measured merge-abort case), a non-conventional subject, or a file whose own comments declare it
  temporary. `--reap` alone deletes an already-merged lane, and clears the `graphify-out/` the commit
  hook regenerates — without which `worktree remove` DEREGISTERS the lane and then fails, stranding a
  directory git no longer knows about.
- **Lanes = `.claude/tools/worktrees.py`**, never the workflow tool's built-in worktree
  isolation. `create` → locked worktree `<bare root>/lanes/wt-<job>` on `work/<job>`, from a SHA,
  `--no-track`; merges read `merge(<scope>): <job> lane`. `remove` deletes the worktree, its lane build
  dirs, then `branch -d` (refuses unmerged work). `stale [--delete] [--delete-remote]` reports, and
  only on request deletes, branches and worktrees PROVEN merged, local and remote (`0b1b3759`,
  `c5c7cc6e`).
- **Build scratch lives under ONE declared scratch root** (DL-350 item 1, `3887df14`):
  `CASCADE_SCRATCH_ROOT` in the launching environment, valid only after `reap.py init-root <path>`
  writes its marker; `reap.py root` prints it, undeclared refuses naming it. Standing gate dirs
  (`hylla-gate`, `hylla-gate-tauri`, `hylla-gate-mobile`) and lane dirs `hylla-gate-lane-<job>[-tauri]`
  sit inside it. Where that root is on a given machine is local setup, never tracked docs.
- **Scratch reclaims itself** (`6b439cc7`): `reap.py sweep` deletes lane build dirs whose worktree is
  gone, review scratch of units not in the live registry, and prefixed scratch idle past the declared
  `CASCADE_REAP_IDLE_HOURS` with nothing open inside; an undecidable case keeps the path; standing gate
  dirs are never deleted. The lane guard sweeps before it refuses on `CASCADE_MIN_FREE_GIB` (launch
  env, no default).
- **Gates.** Pre-push = HYLLA §2.1 incl. `step foundation`. Hosted CI and its local mirror
  (`cargo xtask ci-job <job|all|changed>`, pre-push hook): HYLLA §2.1, `CONTRIBUTING.md`.
- **Foundation verdict** = final line `foundation: N test(s), K known red, G green — matches
  KNOWN_RED.txt` + exit 0; the nextest `error: test run failed` above it is expected. Needs the declared
  language servers on PATH. **Run `cargo xtask foundation` for the numbers — a count written here
  rots.** The red list itself is `crates/hylla-foundation/KNOWN_RED.txt`, which carries one line per
  test with its owning unit and why it is red, and only ever shrinks (DL-348 item 10).

### 2. Landed since `03affbfd` (commit = where the proof lives; `merge(<scope>)` = its lane)

- **Ingest foundation** (`INGEST_FOUNDATION_PLAN_2026-09-18.md`). U-DOC: HYLLA/SPEC/plan aligned to
  DL-348, gated by `xtask doc-foundation` `dce2e9a9`. U7: LSP sessions with declared bounds, a
  never-ready server refuses `58e9bbe9`. U20: tier-2 pairing scopes by the declared enclosing unit
  `8cb8757d`. IN-TXT: text embeds follow declared unit rules, named nodes, reject stops before spend
  `a2df9fef` `fce2c947`. MD-4: the embedder test hatch requires a deadline `dcb2a852` `3a8df67e`.
  CAS-DRIFT: `StorageError::CasDrift` carries a typed `CasDriftCause` `e97f233a`. Storage/LLM: exact
  mode builds no ANN index, ANN parameters declared `a6ece2ad`; vector hits carry kind, name, veracity
  `0eba7517`; embedding batches honour a declared byte limit `c6e390ff`; every outbound model client
  carries the declared timeouts `2b3d3095`. Bench: graphify head-to-head harness + scored key + graphify
  baseline run `a89de816` `fea73d05`; CoIR/BEIR baselines, exact and approximate sweeps `d524eefb`.
  Known-red reasons corrected `86d81274`; `doc-counts` reads the current crate table `9e51d43e`.
- **Link hardening + Face ID + QR** (DL-350 items 2, 4, 5). Phone takes link limits from the desktop,
  pins after admission `b10ebd72`; independent Noise implementation for a differential test `df0fa7d8`;
  mac1, handshake caps, padded records, paced input and output `6368596e`. Face ID lock over a
  keychain-protected device key `9d909f8a` `c4b3091f`. QR: dependencies `de76b6c1`, desktop pairing
  panel shows a QR `d359bab7`, phone scans it `d2854c4f`.
- **Phone/desktop UI.** Phone chrome follows the mobile build, never window width `9fe8d05b`; phone
  editor saves, shows unsaved state, stops zooming `8232c6f1`; dead sigma stack and duplicate
  CodeMirror core dropped, size rebaselined `add33959`.
- **TypeScript 7:** `tsc --lsp --stdio` is the seeded TS/JS/TSX server, TS 7 across app and mobile, CI
  language servers in `.github/actions/language-servers` `70141151`.
- **CI-local:** every hosted job is a `cargo xtask ci-job <job>` entry point, workflow drift check,
  case-collision guard, pre-push hook on a clean checkout, Linux jobs through `act` `1954f7a4`
  `177f9cb6` `ee268703`.
- **Deps:** bage `v0.9.0` `23d4b08c`, `v0.9.1` `b41f4731` (public `did_open`, `implementation`,
  `prepare_type_hierarchy`); rustls 0.23.45 for RUSTSEC-2026-0285 `ef6e8829`.
- **Cleanup tooling:** `reap.py sweep` `6b439cc7`; `worktrees.py stale` local + remote `0b1b3759`
  `c5c7cc6e`; declared scratch root `3887df14`.
- **Ingest foundation, the founding model.** U7b/U8/U10/U11 together: language servers run on a copy
  and enrichment ships a definition `d756fe8c`; `calls` edges, container nodes, the artifact node and
  dependency levels `6b753745` (`0460bf91`). U18a ordered span edges so every byte sits in one leaf
  piece `be78ae41`. Re-ingest keeps summaries nothing changed under `8524e680` (`carryover.rs`). Every
  language declares its unit kinds and its server `d4fcaa44`; a container embeds its summary and not
  its bytes `75184e7f`; the ingest report names each language's embedding rule `cdf7449c`;
  `file.Source` holds the bytes and vector search refuses it `a5720798`; MCP ingest fixtures match the
  container rule `c7227d91`. Ingest refuses an open GDD edit session instead of deleting it
  `794c3562` (detail in §1, GDD).
- **Concept.** A multi-scope write lands whole or not at all `ec68db1a`; refine lowering lands whole
  or not at all `319dd0ba` (`hylla_concept::lower` + `Storage::apply_concept_refine`, libsql
  override). Concept MCP tools driven through the real binary `8ef8dc0e`; the seeded e2e corpus
  carries declared concept groups `e63072ef`.
- **Prompts.** Declared rows replace the compiled registry `f497abc3` (`Template.body` is now `Cow`,
  so a settings.db body is expressible); a run uses the template edited for that node kind `9780a1b6`;
  the editor saves to the profile you were editing `e4c5e951`.
- **Enrichment.** Declared claim leases so concurrent summarizers never share `f25e08e4`; a high-level
  unit is offered while an unrelated low level pends `f8bdc3b7`.
- **CLI + MCP.** `hylla routes` and `hylla search` `ae5f94bd`, a snapshot search ranking from the pin
  it names `6413f495`; admin tool families wired and search hits show where they live `d919d76d`;
  import grounding, declarable template bodies and required authority `38317a27`.
- **FE.** The graph view reports what it does not draw `822a8bc7` and the HUD says how many nodes are
  not drawn `f8026aa5`; labels keep the name that identifies the node `777327a3`; the devserver search
  route reaches the HTTP leg `8483432a`; an embedding route is declarable from the app
  `6f6bae2c` (`EmbeddingRoutePanel.tsx`); the first screen says what Hylla is `9d2b314c`.
- **Test tiers.** A tier that drives the REAL desktop app over real IPC `d599cbb1` — WebDriver served
  inside the app behind the `wdio` Cargo feature, off by default, because macOS ships no WKWebView
  driver (`app/tests/real-app/README.md`); it ADDS to Playwright and is not in `step e2e`. The e2e
  tier seeds a standalone fixture it can actually ingest `0c797003`.

### 3. Landed before `03affbfd` (proof anchors)

- **Kanban over MCP.** `work.db` work graph through the storage trait `7b8a37ad`; declared lock wait +
  guarded node-with-edges create `4a3e8e13` `133b0cd2`; lost create race = typed drift `9fdd4748`; runs
  project as moving cards `6557c3d6`, CLI runs + guarded revise `6bd0b3f8`; event causality recorded and
  queryable `23bcecec`; declared gate suspends durably until answered/expired `f6c17fd8`; resume by id
  via recorded child admission `634b2320`; MCP card tools `e90f1ab0`; orchestrator runs/resumes gated
  workflows over MCP `902e5e3b`; per-agent lagom policy pins card + agent id `b34911b8`;
  plan-build-review process + prompts as editable definitions `07310c6d`; board reads cards + declared
  columns `56ce7f4d`; open/answer a card `8bc0f625`; answer resumes the run, fresh installs get the
  shipped workflow `5862c2fb`; e2e kanban spec seeds real runs `9480280e`; reads never see another
  task's open write `ad4ebade`; test processes never resolve the real data dir `6f81c932`.
- **Desktop.** Hylla name/icons `135cd3b4`; declared settings file in the data dir `97dc23be`; startup
  refusal is loud (native dialog, non-zero exit) `0219a4a7` `64e549f7`; settings.db open waits within
  the declared lock budget `3e5e61be` `78ba83d6` (`40b71b36`); ingest refuses a missing language server
  with the install hint `4a31f3b6`.
- **Phone = full app** (`PHONE_FULL_APP_PLAN_2026-09-18.md`). R0 `c4100c25`; U1 `592edd65`; U2
  `7248eb3f`; P1 `6cea11fa`; U3 `1121bc02` (`b503eff0`); bounded outbound queue `230e91c0`; U7a-d
  `d0f7fb15` `fd3ad0e7` `de8aa399` `e20d92de` (`eaeb42f4`); P2 `aaead047`; U4 `31324b8b`; U6
  `63707f71`; U7w `009f2299`; P3 + A1 `15a6a176` `e8d6b3ec`; L1/L3 `f4ecd43c`; U5 + U5b + U8
  `c70dac44`; L2 `0c22c5a9`; L4 `9859b74d`; iOS app hosts Hylla's UI, URL shell retired `070d06b3`
  `6612683a`; simulator fixes `8fd92bd1` `2f52be8b` `32136457`.
- **Encrypted link** (`PHONE_LINK_ENCRYPTION_PLAN_2026-09-18.md`; snow `=0.10.0`, DL-349 item 3). E0
  `c59219bf` `b87a8fd4` `2885517f` `893223b6`; E1-E4 `58a83f51`; M1 `42c9c5ae`; D1 `b74e1581`; M2
  `a1389fa2`; D2 `87c45e18`; W1 `2e8f0a28`; D6 `89cf638f`; W2 `2bb2fcdd`; D3/D7/D4/D5 executed proofs
  `d55283ae`; R1 plaintext retired, phone CSP `connect-src 'self' ipc:` `75815c44`; signed simulator
  build `ios:build:sim:dev:signed` `99511d7d`.
- **Ingest foundation** (`INGEST_FOUNDATION_PLAN_2026-09-18.md`). F0a `4aec3e21` (`6471efe0`); F0b
  `9f72104e`; U1a/U1b as seeded editable definitions `5627fbcb` `5e41d493` `5f41d66b`; U2/U3
  `68ac3e1d`; U4 + U4r root-relative ids `a7ae8f35`; U5 branch guard `781af68c`; U13 `e154dd66`;
  U19 exact search default `ba5d1f57`; U19b declared approximate mode `65982173`; U18c FTS5 external
  content `b675d014`; U15 storage (content + summary vector per node) `db96cd8b`; B1 benchmark harness
  `6e502a35`.
- **Lane tooling.** Build-dir reaping, review-copy reaping, disk guard `68cc070d`.

### 4. In flight (lanes: `git worktree list`)

**A lane list written here is stale the moment a lane merges. Read `git worktree list`, then
`git rev-list --count main..work/<job>` per lane** — a lane at zero carries nothing yet.
Lanes are `lanes/wt-<job>` on branch `work/<job>`; `.claude/tools/land.py` merges and reaps one.

- **B2 benchmark rerun** — lane `cas-wt-fd-b2run` (locked, kept from before the rename),
  retained graphify head-to-head run artifacts.
- lagom's `golang.org/x/text` advisory fix merged upstream.

### 5. Blocked or owed

- **Owed, measured, fix as the work passes them:**
  - `cargo_target_guard.py` is NOT on main — not the file, not in `.claude/settings.json`. HYLLA §2
    and `.hylla/MACHINE.md` both describe it as enforced. It exists only uncommitted in `wt-portharden`.
  - `.hylla/MACHINE.md` claims `reap.py sweep` reaps simulators and act containers. Zero code does.
  - `app/src-tauri/Cargo.lock` still resolves pdfium-render `0.9.2`, the version that fails to compile
    on aarch64-Linux. The workspace bump never reached the desktop app.
  - **The e2e tier is RED on main: 26 failing specs, measured on unchanged ports.** Hidden because
    neither the §2.1 gate nor hosted CI runs it. Includes a11y contrast, console errors in
    `keyring-toast.spec.ts` and `sidebars.spec.ts`, a duplicate "Open the graph" button (strict mode),
    the `settled-summary` ledger missing 14 files, a 400 from the embedding-route backend, and flaky
    `graph-canvas` / `graph` / `trust` specs. Every lane now runs e2e on its own ports automatically
    (`app/tests/e2e-ports.ts`), so the tier can run in parallel.
  - Lanes do not set `CARGO_PROFILE_TEST_DEBUG=0` (the gate does): 1.2-3.2 GB of `.o` per lane.
  - Suspected poisoned-artifact cause, UNMEASURED: the pre-push clean checkout builds into the standing
    gate dir (`xtask/src/prepush.rs`), and workspace unit hashes are path-independent, so a later gate
    may accept the pushed tree's artifacts as fresh.
- **The ingest chain owed is exactly the owning units in `crates/hylla-foundation/KNOWN_RED.txt`,
  and that file is the authority — read it, not a chain drawn here.** The list has shrunk to U6 and
  U14g; U18b, U4g, U9 and U9c are struck. U9b's upstream half (bage `implementation`, type
  hierarchy) ships in bage `v0.9.1`.
- **U8p IS CLOSED.** `lsp::calls_edge_cross_file_python` and `levels::caller_level_exceeds_callee_level`
  both PASS; their lines are struck from `KNOWN_RED.txt`. The ratchet caught it — it fails in BOTH
  directions, so a listed test that passes is as red as an unlisted one that fails.
- **U14g now reaches its behaviour and stops there:** the edit lands and its own file's rows advance,
  but no production writer sets `Enrichment.review_due`, so the caller, its containers and the
  artifact node keep the summaries they had. That is the refutation-propagation gap HYLLA §1 already
  marks as design-not-shipped, surfacing as a foundation test.
- **Phone work is now self-verifiable ON A SIMULATOR and only there.** An agent pairs its own
  desktop build to its own simulator with no developer involvement — own ports, own `HYLLA_DATA_DIR`,
  own device — per `app/tests/self-pair/README.md` and `self-pair.sh`. **Pin the 26.4 runtime: the
  app does not launch on iOS 27 at all** (`UIScene life cycle is required for apps built with this
  SDK`), which is a product break, not a rig detail. Still the developer's alone: QR scan and Face ID
  on a REAL iPhone, phone HV and link HV+ (packet capture: no canary, secret or key), and the device
  probes in `PHONE_TERMINAL_INPUT_RESEARCH_2026-09-18.md`.
- **B4** (speed/size at matched recall).
- **TOPOLOGICAL community detection** (HYLLA §7 parity gate) — no owner.
- **A history cleanup is owed before any public release.**
- **THE ALLOWLIST FLOOR IS UNBUILT, AND A DENYLIST CANNOT REPLACE IT.** Claude's BUILTIN tool set
  changes between CLI versions, so any list we ship is correct only against the version we checked —
  a new read-capable builtin is reachable BY DEFAULT the day it ships. This is HYLLA §1's own
  "deny-by-name is NOT a capability boundary" surfacing in the shipped adapter. The floor is
  `--permission-mode dontAsk` plus explicit `--allowed-tools`; `crates/hylla-harness/src/adapters/claude.rs`
  emits NEITHER. DL-156 wants it, `docs/MVP_EXECUTION_PLAN.md` names WF5C.
- **TYPESCRIPT FORMATTING IS GATED NOWHERE** while Rust formatting is gated three times (§2.1,
  hosted CI, and a commit hook). `app/package.json` already declares `format:check`; nothing calls
  it, so an unformatted TS file lands silently.
- ~~Two compiled policies where §1 requires a declared registry~~ — **CLOSED.** `HookKind` and
  `FailureMode` are now declaration-supplied registries, and MAST ships as the replaceable
  `crates/hylla-workflow/definitions/taxonomies/mast.json`. Events and kanban columns were already
  open; all four now are.
- **BAGE DROPS A DIAGNOSTICS PUBLISH WHOSE URI THE SERVER CASE-FOLDED — REAL, AND UNREACHABLE FROM
  HYLLA TODAY.** `bage` v0.9.2 `src/lsp.rs` `drain_to_barrier` compares `p.uri.as_str() != want`
  BYTE FOR BYTE (re-derived against the pinned checkout, not a probe's word). On a case-insensitive
  filesystem `tsc --lsp --stdio` publishes `tsconfig.json` diagnostics under a LOWERCASED uri, so
  the publish is discarded and the call ends in `DiagnosticsTimeout` — and a root under the platform
  data dir (`…/Library/Application Support/…`) always has uppercase components.
  **BUT `drain_to_barrier`'s only caller is `Client::diagnostics`, and HYLLA CALLS IT NOWHERE:**
  `crates/hylla-ingest/src/lsp/` never mentions diagnostics. So no shipped path hits this, and it is
  a latent defect to fix before someone wires diagnostics up, not a live break.
  **Per DL-307 it is fixed IN BAGE, released, and bumped — never shimmed in Hylla.**
- **THE AUDIT AGENT HAS NO PRODUCTION CALLER.** `hylla-runtime` and `hylla-cli` reference neither
  `AuditReport` nor `FailureTaxonomy`; `hylla-workflow/src/lib.rs` only declares the module and
  re-exports it. So the open registry refuses an invented failure mode in tests and nowhere else —
  a built capability nothing reaches. The registry work is not the defect; the missing wiring is.
- **A WAVE THAT BUILDS THE PHONE APP CANNOT ALSO GATE, AND THAT IS THE RATCHET WORKING.**
  `xtask/src/foundation.rs` refuses above `LOAD_PER_CORE_BOUND (4.0) * cores` = 48 here, because the
  suite is timing-sensitive. A signed iOS build runs `xcodebuild`, `swift-frontend`, `clang` and
  `node` — none of which is `rustc` — so measured load 694 while only THREE `rustc` ran. **High load
  with few `rustc` is evidence of a non-Rust build, not of a broken oracle:** with that build
  finished and ~900 simulator processes still resident, load read 48. Schedule phone-build work and
  the gate in different windows; never raise the ceiling or reach for its declared override to get
  a green.

### 6. Open developer questions

- **Q6** language servers execute repo code; a trust binding would narrow DL-250, so it is the
  developer's alone.
- **LSP IN THE DEFAULT DENY SET, AND WHETHER DEFAULTS SPLIT BY ROLE.** Recommendation in hand and
  measured, not argued: deny `LSP` for the enrichment route. An enrichment agent is
  `hylla_enrichment_context` in, `hylla_submit_summary` out, grounded through gated MCP — an executed
  control returned symbol names, signatures and line numbers off disk, and `hover` returns doc
  comments verbatim; LSP takes an ABSOLUTE path, so a RunDir cwd does not contain it. For claude a
  bare-name deny also removes the tool from the model's CONTEXT, so the cost is negative. **The part
  that is genuinely the developer's: the SPLIT.** A GDD-editor route plausibly wants LSP, DL-304
  item 1c makes the deny set per-ROUTE, but the shipped assets are per-HARNESS and cannot express it.
- Q1 and Q2 are ruled by the developer (DL-351 items 1 and 4); Q3 is superseded by the developer's
  per-branch ruling; Q4, Q5 and Q7-Q12 are ruled by the orchestrator (plan file). Also open per `FOLLOWUPS_2026-09-18.md`:
  process fork (A)/(B), safeguards 1 and 3-7, founding requirements M1-M6.

### 7. Known follow-ups

`docs/evidence/FOLLOWUPS_2026-09-18.md` is the list until the kanban workflow carries them as cards.
Some items there may already be closed by later commits; re-derive each before acting. Machine setup
(desktop dev build, simulator, phone) is local-only and not recorded here.

## 1. WHAT MVP STILL OWES — the intent, and where it actually lives

**No tracker carries all of this yet, which is the reason this section exists.** Work runs as Claude
Code workflows (DL-348 item 17) until Hylla's kanban carries it (item 18); the held cascade records are
not owners. Read the authorities, not this list — it is a map of where to look, and every line of it is
a claim to check.

The MVP bar is **Hylla dogfooding itself**, and the named parity gate is genuine TOPOLOGICAL community
detection (HYLLA §7's graphify exit condition), because graphify has communities and Hylla does not.

- **Prompt template functionality** — per node-TYPE × ACTION × PROFILE, no generic fallback, editable
  in the FE and through orch MCP, persisted in settings.db (HYLLA §1 *Prompts fully customizable*,
  DL-253). Workflow prompts, including `workflow/judge/score` and `workflow/fusion/compose`, ship as
  seeded editable definitions (`07310c6d`); derive seeding of every other node-type × action × profile
  from the code. `Template.body` is a `Cow`, so a settings.db body is expressible rather than blocked
  on `&'static str` (`38317a27`, `f497abc3`; DL-297).
- **Ingestion, and PARALLELISM within it** — bounded parallelism at EVERY phase with a single-writer
  apply, and **every concurrency bound DECLARED rather than compiled** (HYLLA §10 `hylla-ingest`).
  Independent per-file work and independent network requests fan out; only the WRITE is serial;
  results must reassemble deterministically so changing a bound cannot change the output.
- **Summaries / enrichment** — agent-driven by default, ready-NOW per-node feed, containment-scoped
  child-completeness gate, durable per-node completion (HYLLA §1 *Summary enforcement*, §10
  `hylla-enrich`). Generation MUST run as spawned harness agents (DL-193/DL-300, DL-351 item 3). A node
  is offered the moment its dependencies and children are done; levels are presentation and never
  schedule work (DL-351 item 2). A changed dependency re-summarises every dependant up to the artifact
  (DL-348 item 3).
- **Concept node mapping** — embeddings PREFILTER plus LLM pairwise VERDICT over enforced bottom-up
  summaries, exact-sense identity, atomic multi-scope refine lowering with partial per-scope lowering
  FORBIDDEN. Unit sequencing is in `docs/MVP_EXECUTION_PLAN.md` under DL-113/DL-117/DL-119, and
  cross-artifact polysemous correctness may NOT be claimed until E8 lands.
  **The atomic lowering SUBSTRATE has landed and is UNWIRED:** `hylla_concept::lower` +
  `Storage::apply_concept_refine` with a libsql override and real-libsql tests (`319dd0ba`), but the
  only callers in the tree are the crate's own re-export and its test. The refine handler
  (`crates/hylla-concept/src/handlers/submit.rs`) still writes through `apply_cas`. A mechanism with
  no production call path is not a shipped feature.
- **GDD** — edits on a PAIRED COPY only, never live state; user-declared grouping; files-first merge
  then ingest of the merged commit; declared copy-history retention (DL-322 — the normative home is
  SPEC DES-160, INV-177, INV-181). DL-323 item 4 RULED the band lifecycle out of the copy and the
  edit-safety primitives in (KEEP-PART, on the investigation at
  `docs/evidence/GDD_WORKING_BAND_KEEP_OR_REPLACE_2026-09-11.md`). **DL-234 conformance LANDED**
  (`794c3562`): `Pipeline` reads `working_band_state` above every write, the walk and the
  language-server spawn, and returns `IngestError::EditSessionOpen` with band and row count; a read
  failure refuses too, so an unreadable band cannot be taken for "no session". No live-vs-stranded
  discrimination is attempted — nothing in the band records process presence — so recovering an
  abandoned band stays an explicit user act. `reconcile_working_band` still runs, but only BELOW that
  gate, on residue the gate does not report as a session. **The copy itself (DL-322) has not shipped:
  edits still land in place on live state.** **GDD is for developing ANYTHING, not code that tolerates
  documents** (DL-258): prose, papers and books are in scope on the same terms, with a DIRECTORY of
  Markdown a first-class case.
- **Embeddings, chunking and ingest modes** — three ingest modes with FULL the default (DL-296);
  labelled structural-only kept in MVP (DL-320 item 4); a user-declared CHARACTER split size, global
  and per ingest, through Tauri AND MCP; oversized units split into `_N` nodes; embedding units are
  per-language rules — functions and units at about that level embed their CONTENT and their summary,
  containers (modules, crates, packages) embed ONLY their summary (DL-348 item 6, superseding DL-328,
  DL-319 item 5 and DL-320 for function-level code); every summary is embedded. Normative home: SPEC
  DES-120, INV-110, INV-111 (owed correction to DL-348). Derive what the code does today from the code.
- **A uuid on every row of every Hylla database** — corpus, settings and audit — plus deterministic
  path ids on code and content (DL-321; normative home SPEC DES-100).
- **Community detection** — TOPOLOGICAL detection, DL-173 R2 Unit B. No workflow runs it; the
  `54-2026-09-14-community-detection` record is triaged "KEEP after foundation" (recommendation,
  `CASCADE_TRIAGE_31_62_2026-09-18.md`). Until it ships, the
  graphify-parity comparison cannot honestly be made.
- **A declarable NON-AGENT command step in workflows** — cleanup and similar commands a user sets in
  their own workflow (DL-331 item 5). No definition can declare one today, SPEC INV-209 locks the node
  primitives at five, and the design (sixth primitive vs declared harness kind, gating, audit) is an
  open developer fork. No record owns it.
- **Everything deferred on purpose** — `docs/DEFERRED.md`. Deferred is not forgotten, and it is the
  first place to check before minting work that looks new.

## 2. Repository and worktree state

**Branches and worktrees are git state: read `git branch --list` and `git worktree list`, never this
file.** Lanes come from `worktrees.py` (§0-START §1).

**BEFORE DELETING A BRANCH OR WORKTREE:** `rev-list` does NOT see untracked files — check
`git status` inside the worktree too, or an untracked file is destroyed with it.

**WHEN YOU MINT A FRESH BRANCH AND WORKTREE:** build its graph from inside it
(`graphify update .`) and set `GRAPHIFY_GRAPH_JSON` in its gitignored `.claude/settings.local.json` to
its OWN `graphify-out/graph.json`. Without that, its agents answer questions about a different tree —
`.mcp.json` falls back to main's graph, and `${CLAUDE_PROJECT_DIR}` does NOT help because it stays at
the directory the session started in.

`docs/evidence/WA0_workflow_autonomy_start.rs.txt` is a preserved test file, not in main's runnable
suite.

The `post-commit` hook rebuilds the COMMITTING worktree's graph.

**Cascade records are gitignored** (`.gitignore:119`). Cascade state and git state are independent: a
half-finished cascade cannot make a push unsafe, because none of that state is pushed.

## 3. Held cascade records

Nothing runs as a cascade (DL-348 item 17); what is being built is §0-START §4. Cascades 31-62 carry
triage RECOMMENDATIONS pending the developer's ruling in `docs/evidence/CASCADE_TRIAGE_31_62_2026-09-18.md`
(keep / hold / re-cut / close per cascade). Their obligations are not owned until a workflow or a kanban
card takes them.

**Open defect, no owner:** the shipped composite workflows (`judge`, `fusion`, referenced through the `composite` kind) resolve only through
`WorkflowDefinition::load_declared` (`crates/hylla-workflow/src/lib.rs`; callers: the CLI and
`hylla-runtime`), while the devserver (`crates/hylla-fe-api/src/router.rs`) and the Tauri command
(`app/src-tauri/src/settings_cmds.rs`) still call plain `WorkflowDefinition::load`; and
`SHIPPED_COMPOSITES` (`crates/hylla-workflow/src/def.rs`) is compiled in, so a new composite needs a
recompile (DL-196). Write-up: `docs/evidence/HC1_CAPABILITY_REGRESSION.md`.

## 4. OWED NOW — pinned things have rotted, and CI told us behind a green run

**Hosted CI is emitting:** *"Node.js 20 is deprecated. The following actions target Node.js 20 but are
being forced to run on Node.js 24: `actions/setup-node@v4`, `pnpm/action-setup@v4`."* That is an
ANNOTATION on a PASSING run — the platform is already overriding our pins, and no gate will ever go red
for it. **Read annotations, not just conclusions.**

**OWED, and HYLLA §2 now states the rule that governs it:** bring the GitHub Actions versions, the Rust
toolchain, Node, pnpm and the FE dependency tree current. **The 72h rule binds ALL of them, not just
cargo deps** — never older than we have a written reason for, never younger than 72 hours, with an
explicit named security patch as the only exception. The developer's own machine is in scope: a
toolchain that drifts from CI produces failures that reproduce nowhere.

**No workflow owns it;** the held `51-2026-09-14-pin-bumps` record is triaged "KEEP — parallel".
`ci.yml` and `release.yml` still carry `actions/setup-node@v4` and `pnpm/action-setup@v4`; the
`.github/actions/language-servers` composite uses `actions/setup-node@v7.0.0`.
pnpm 12.4.1 and Node 26.8.2 already landed as a security bump (DL-327) — do not let the rest sit, because the next
forced runtime bump breaks a build on someone else's schedule rather than ours. The eventual product answer is `docs/DEFERRED.md` **RM38**, a
declared user-triggered staleness check for GDD projects — roadmap, and deliberately not MVP.

## 5. Gate and CI

This file records no gate result: run §2.1 on HEAD for one; hosted CI state is `gh run list`. The recipe is HYLLA §2.1. **Read the `GATE_RESULT` token out of a log file** — a wrapper ending
`; echo` has reported exit 0 over a failing gate.

## 6. Standing hazards worth re-reading before you trust a result

- **A verdict from a codex sandbox carries that sandbox's environment.** A builder reported 327 e2e
  failures attributing 318 to a Chromium Mach-port denial; ZERO reproduce here. But the remaining 9
  were real enough to hide a genuine `step e2e` breaker, so neither accept nor dismiss a
  sandbox-attributed failure — re-run it here.
- **A self-report can honestly deny work it did.** A planner's process paragraph said "no writes
  anywhere, did not invoke node.py" while its own verdict said "REPAIR APPLIED" and the bytes showed
  the repair on disk. The paragraph was stale across a resume. Audit the stream and the bytes.
- **`grep` here is `ugrep` and rejects `--no-ignore`**, printing nothing to stdout while erroring to
  stderr. Every absence claim built on it is VOID. Use `rg`.
