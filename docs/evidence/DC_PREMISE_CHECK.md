## DECISION: `RE-SCOPE` — with a `SUPERSEDE` subset inside `DC-A-v2`

The root's absorption claim at `DC.json:9` is **partially false**. It narrowed out *app-originated editing*; it did **not** narrow out *a GDD surface in the app*, which is what the developer actually retracted. The children encode the retracted premise and the re-cut made it worse, not better.

---

### How I sampled (say it plainly, I did not read all 87)

87 = 43 under `DC-A-v2` + 44 under `DC-C-v2` (re-derived: `rg -l '"parent": "DC-A-v2"'` → 43; `DC-C-v2` → 44). Of those, **52 are QA twins** and **35 are substantive** (17 + 18).

- **Full reads (12):** `DC.json`, `SB.json`, `DC-A-v2.json`, `DC-C-v2.json`, `DC-A13.json`, `DC-A14.json`, plus heads (lines 1-40) of `DC-A8`, `DC-A9`, `DC-A11`, `DC-A12`, `DC-A3`, `DC-A15`.
- **Objective-line reads (9):** `DC-A1`, `DC-A2`, `DC-A4`, `DC-A5`, `DC-A6`, `DC-A7`, `DC-A10`, `DC-A16`, `DC-A17`.
- **Title + `kind` + `parent` sweep across every non-QA node in both cascades** (25 `DC-A*`, 33 `DC-C*`, 29 `SB*`), plus `paths` on `SB-A8`/`SB-B1`/`SB-B2`/`SB-B3`.
- **Zero QA-twin records read.** I did not sample the 52 twins at all; if the twins carry premise-dependent clauses those are unmeasured here.

---

### 1. Do the children work under the corrected framing?

**`DC-C-v2` (18 substantive nodes): YES, entirely unaffected.** Zero GUI content. Harness profile seeding (`DC-C1`, `DC-C3`, `DC-C4*`, `DC-C5`), PDF caps (`DC-C2`, `DC-C9*`, `DC-C12*`), audit retention (`DC-C7`, `DC-C10`, `DC-C11`), search budget (`DC-C14*`), deletion debt (`DC-C13*`, `DC-C15`, `DC-C16`), operator config path to MCP (`DC-C8`, `DC-C8-serve`). Under the corrected premise these get **more** load-bearing, not less: the in-terminal CLI harness is precisely what `DC-C1`/`DC-C3`/`DC-C4-argv`/`DC-C8-serve` exist to make work. `rg -i -c 'tauri|desktop|app/src'` over `DC-C*.json` returns hits in only 4 of 33 files, all incidental.

**`DC-A-v2` (17 substantive + 6 probes): SPLIT.** The M1 (graph window) and M2 (ingest launcher) arms survive. The **entire M6 arm assumes the developer drives GDD through Tauri GUI** and is dead.

**Timing is the decisive evidence, and it refutes the absorption claim.** `SB-A-v2.json:5` and `SB-B-v2.json:5` both `"created": "2026-09-09T21:13:06Z"`. `DC-A-v2.json:5` `"created": "2026-09-09T22:19:31Z"`, `DC-C-v2.json:5` `:32Z`. The DC segments were re-cut **66 minutes after** the corrected-premise cascade was re-cut — and `DC-A-v2.json:9` still titles itself `"the cockpit: …commit or abandon an externally opened GDD session (re-cut after the DL-237 cap)"` and `DC-A-v2.json:17` still requires `"DC-A14 observes desktop control of externally created GDD sessions"`. The re-cut had the correction available and did not apply it.

---

### 2. Dead droplets — literal clause, re-derived coordinate

`SB.json:9` is the retracting text: *"Under the corrected premise the app does NOT need a GDD surface, and the absence of one is correct by design rather than a gap"* and *"EXPLICITLY OUT: … any GDD surface in the app."*

| id | `file:line` | literal dead clause |
|---|---|---|
| **DC-A13** | `DC-A13.json:9` | `"The cockpit surface: for the currently scoped artifact, show whether a GDD working band is open, and offer Commit and Abandon behind an explicit confirm. It lives in the GRAPH window…"` |
| **DC-A13** | `DC-A13.json:24` | `"GddPanel is a semantic labelled region in the graph window … and the band from the DC-A8 workingBand client method"` |
| **DC-A14** | `DC-A14.json:8` | title: `"M6 acceptance: manage one real GDD session end to end from the desktop app"` |
| **DC-A14** | `DC-A14.json:24` | `"the panel action produces a real scratch-branch commit, promotes the session, and returns the panel to no open session"` |
| **DC-A12** | `DC-A12.json:23` | `"gddCommit and gddAbandon in app/src/lib/hylla/client.ts gain their TAURI arm … they invoke the hylla_gdd_commit and hylla_gdd_abandon commands DC-A11 registered"` |
| **DC-A11** | `DC-A11.json:9` | `"The SECOND host, and the one the developer actually drives."` — the retracted premise stated as fact |
| **DC-A11** | `DC-A11.json:29` | `"The desktop is the host a developer actually uses, so a defaulted path here would silently point the trust anchor at whatever directory the shell happens to hold."` |
| **DC-A11-probe** | (probe for the above) | dead with its target |
| **DC-A10** | `DC-A10.json:9` | `"Join DC-A9 public surface to the ONE host a Playwright spec can reach."` — the only consumer of these routes is `DC-A13`'s panel |
| **DC-A10-probe** | (probe for the above) | dead with its target |
| **DC-A9** | `DC-A9.json:9` | `"Add thin pub delegations so a second in-process caller reuses the one implementation."` — the "second in-process caller" is `DC-A10`/`DC-A11`; with those dead this is speculative YAGNI with zero consumers |
| **DC-A8** | `DC-A8.json:9` | `"The read half of the GDD cockpit … Project it onto FeApi, the devserver and the Tauri command surface so the panel can show whether a session is open."` |
| **DC-A8** | `DC-A8.json:32` | `"The devserver exposes it as GET /working_band … app/src-tauri/src/hylla.rs exposes hylla_working_band … The TS client gains workingBand"` |

And the root itself: **`DC.json:16`** — `"DC-A14 observes an externally created working band and desktop commit and abandon. All three must complete with recorded observations."` The root acceptance *requires* the retracted surface. `DC.json:9`'s absorption claim does not reach this clause in its own file.

Same at segment level: **`DC-A-v2.json:17`** and **`DC-A-v2.json:19`** (`"The HTTP and Tauri GDD hosts delegate to the shared MCP implementation, and the client selects the correct transport."`).

---

### 3. Salvageable vs delete, per droplet

Your instinct is right — the guards mostly survive, but here the *host* dies, so the split is unusually uneven.

**SUPERSEDE (delete the feature, no host remains):**
- **`DC-A13`, `DC-A14`, `DC-A11`, `DC-A11-probe`, `DC-A12`** — pure app-GDD-surface. `DC-A13`'s two guards (`:27` no-request-before-confirm, `:28` disabled-while-blank trust anchor) are good guards attached to a component that must not exist. Nothing to re-point them at.
- **`DC-A9`** — additionally carries a structural defect independent of the premise: `DC-A9.json:13` has `"blocked_by": ["DC-SEAL"]`, a build droplet blocked on its own cascade's seal. Retire rather than repair.

**RE-SCOPE (a real, premise-independent asset is trapped inside):**
- **`DC-A8` → Rust half only.** `DC-A8.json:30-31` — `FeApi::working_band` returning `Option<WorkingBandState>` with the oracle that *"None … is NEVER collapsed into a zero-valued band"* — is a genuine contract lock over `Storage::working_band_state`, and it is the same shape `SB-B7`/`SB-B8` pin for the trust binding (`"pin Tauri/HTTP preservation of a stored empty artifact ID"`). **Change:** strike `DC-A8.json:32` in full (the devserver route, `hylla_working_band`, and the TS `workingBand` client method); keep `:30`, `:31`, `:33`. Drop `app/src-tauri/src/hylla.rs`, `app/src-tauri/src/lib.rs`, `app/src/lib/hylla/client.ts`, `app/src/lib/hylla/types.ts` from `DC-A8.json:17-25` — which also clears four of the nine cascade-36 file collisions below.
- **`DC-A10` → guard only.** `DC-A10.json` acceptance names the `cors_layer_is_the_terminal_call_of_the_only_router_construction` obligation; `SB-B2` adds a route to the same router statement and needs exactly that guard named in *its* filter. Transfer the clause to `SB-B2`, retire `DC-A10`.

**STANDS unchanged (premise-independent, verified at bytes):**
- **`DC-A1`, `DC-A2`, `DC-A3`** — graph window. The correction retracts the *GDD* surface, not the graph viewer; `SB.json:17` positively requires *"a caller holding only the app can obtain that artifact"*, and HYLLA.md §9 makes the graph view normative. `DC-A2.json:9`'s stated residual (no Playwright oracle for the main-window palette) is honest and survives.
- **`DC-A4`, `DC-A4-probe`, `DC-A5`, `DC-A6`, `DC-A7`, `DC-A7-probe`, `DC-A16`, `DC-A16-probe`, `DC-A17`, `DC-A17-probe`, `DC-A15`** — these refine an **already-shipped** surface, not a new cockpit. Confirmed at bytes: the launcher is `app/src/features/graph/GraphPage.tsx` (`rg -l -i ingest app/src/features/` → `graph/GraphPage.tsx`, `graph/ArtifactPane.tsx`, `trust/TrustDialog.tsx`). `DC-A5.json:9` carries a measured live defect that is completely independent of who drives the app: *"ingesting this repo from the app filed it under the artifact main, because the worktree directory is named main. The identity of everything ingested from the app is therefore an accident of directory naming."* That is a corpus-identity bug and it must be fixed whether the developer clicks or types.
  - **One clause to change in `DC-A15`:** nothing in its own acceptance is dead, but `DC-A15.json:12-16` `blocked_by` is clean while **`DC.json:16`** couples it to `DC-A14`. Strike `DC-A14` from that root clause.
- **All 18 `DC-C-v2` children** — untouched.

---

### 4. Overlap with cascade 36 — colliding pairs

Not "two plans building the same thing." **Different features, same seams — nine unserialized shared-file pairs across two live cascades, and `node.py` cannot express a cross-cascade `blocked_by`.**

| shared file | cascade 35 | cascade 36 |
|---|---|---|
| `crates/hylla-fe-api/src/bin/devserver.rs` | `DC-A8`, `DC-A10` | `SB-B2` |
| `app/src-tauri/src/lib.rs` | `DC-A8`, `DC-A11` | `SB-B1` |
| `app/src-tauri/src/hylla.rs` | `DC-A8`, `DC-A15`, `DC-A4` | `SB-B3` |
| `app/src/lib/hylla/client.ts` | `DC-A8`, `DC-A12` | `SB-A8` |

Paths re-derived: `SB-B1.json:16-17`, `SB-B2.json:16`, `SB-B3.json:17`, `SB-A8.json:18-19`, `DC-A8.json:17-25`, `DC-A11.json:18-22`, `DC-A12.json:17-20`, `DC-A15.json:17-19`.

The `devserver.rs` pair is the sharp one: `DC-A8.json:33` and `SB-B2` **both** add a route to the single router-construction statement that must terminate in the `dev_cors` layer. Two builders landing there concurrently is a merge conflict at best and an ungated route at worst.

**The one true duplicate-pattern pair: `DC-A12` ↔ `SB-A8`.** Both add a transport-dispatching client method pair to `app/src/lib/hylla/client.ts` plus a test asserting *which channel* was used. `DC-A12.json:25` even names the improvement it declines to make (*"Making dispatch derivable from one table is a real improvement and is NOT in this segment"*). `SB-A8` survives the premise correction and `DC-A12` does not, so `SB-A8` should absorb that duty.

**After the re-scope above, seven of the nine collisions disappear**, leaving only `DC-A4`/`DC-A15` ↔ `SB-B3` on `app/src-tauri/src/hylla.rs`, which needs an explicit ordering note the cascade tooling cannot record.

---

### Two structural defects found in passing (premise-independent, worth their own repair)

1. **Five of the six named probes are orphaned.** `DC-A-v2.json:20` asserts *"This segment owns six risky-target probes: DC-A4-probe, DC-A7-probe, DC-A10-probe, DC-A11-probe, DC-A16-probe and DC-A17-probe."* At bytes, `"parent": null` on `DC-A4-probe.json:4`, `DC-A7-probe.json:4`, `DC-A10-probe.json:4`, `DC-A11-probe.json:4`, `DC-A16-probe.json:4`. Only `DC-A17-probe.json:4` is parented to `DC-A-v2`. Since `DC-A-v2.json:33` sets `"require_children_complete": true`, **five probes the segment claims to own do not gate its join.** The clause is unfalsifiable as written and false as read.
2. **`DC-A17` is inverted with its own probe.** `DC-A17.json:4` is `"parent": null` while `DC-A17-probe.json:4` is `"parent": "DC-A-v2"` — the build droplet is outside the segment and its probe is inside.

---

## VERDICT

**`RE-SCOPE`.**

- **`DC-C-v2`: STANDS entire.** 18 substantive children, zero premise dependency, and the corrected framing raises their priority. Send it to plan-QA as-is.
- **`DC-A-v2`: RE-SCOPE, with `DC-A8`→`DC-A14` superseded.** Retire `DC-A9`, `DC-A10`, `DC-A10-probe`, `DC-A11`, `DC-A11-probe`, `DC-A12`, `DC-A13`, `DC-A14` (8 nodes + their 16 twins). Re-scope `DC-A8` to its Rust half. Transfer `DC-A10`'s terminal-CORS-layer guard to `SB-B2`. Keep `DC-A1`-`DC-A7`, `DC-A15`, `DC-A16`, `DC-A17` and their probes untouched.
- **Root and segment clauses to change, exact text:**
  - `DC.json:16` — strike `"DC-A14 observes an externally created working band and desktop commit and abandon."` and change `"All three must complete"` → `"Both must complete"`.
  - `DC-A-v2.json:9` — title: drop `", and inspect, commit or abandon an externally opened GDD session"` and the word `"cockpit"`.
  - `DC-A-v2.json:17` — strike `"; DC-A14 observes desktop control of externally created GDD sessions"`; change `"All three are required"` → `"Both are required"`.
  - `DC-A-v2.json:19` — strike the clause entirely (`"The HTTP and Tauri GDD hosts delegate to the shared MCP implementation…"`).
  - `DC-A-v2.json:20` — re-derive the probe list against actual `parent` fields before it can be graded.
- **Do not dispatch `DC-A-v2` to plan-QA until the above lands.** A plan-QA pass over the current bytes will grade a segment whose title, root acceptance and segment acceptance all assert a surface the developer ruled correct-by-absence 66 minutes before the segment was re-cut.

**SUSPECTED, not verified:** the 52 QA twins are unread. If any twin carries a premise-dependent acceptance clause of its own, it is not covered by this analysis.

**Files, all absolute:**
`/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/35-2026-09-06-dogfood-cockpit/{DC,DC-A-v2,DC-C-v2,DC-A8,DC-A9,DC-A10,DC-A11,DC-A12,DC-A13,DC-A14,DC-A15}.json`
`/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/36-2026-09-06-space-corpus-binding/{SB,SB-A-v2,SB-B-v2,SB-A8,SB-B1,SB-B2,SB-B3}.json`

**Wrote nothing.** No node record touched, no git mutation, no source edit. I received no instruction preferring shell tools over the built-ins during this session.
