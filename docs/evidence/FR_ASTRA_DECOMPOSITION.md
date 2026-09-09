VERDICT: SUPPORTED

The reachability and prompt-profile defects are supported by source inspection. I read FR in full, including its comment, and both evidence reports. I did not rerun the reported build, suite, or binary launch.

Proposed IDs below are unminted. Paths are proposed implementation/test scope, not changes made.

1. **FR-DI — Distinct dev installation [BLOCKING]**
   - **Objective:** Package a genuine DEV desktop application alongside STABLE.
   - **Paths:** `app/src-tauri/tauri.dev.conf.json` (new), `app/src-tauri/tauri.conf.json`, `app/package.json`, `app/tests/desktop/install-identity.*` (new).
   - **ONE observable:** Both packaged applications coexist and launch independently.
   - **blocked_by:** `[]`
   - **Instrument:** Bundle metadata inspection plus native launch; no Playwright.
   - **Guards:** No stable installation replacement; no terax rename; no browser-only deliverable.

2. **FR-DD — Separate dev data [BLOCKING]**
   - **Objective:** Ensure the declared DEV launch uses isolated persistent state.
   - **Paths:** `app/package.json`, `app/src-tauri/src/hylla.rs`, `crates/hylla-config/src/data_dir.rs`, `app/tests/desktop/data-isolation.*` (new).
   - **ONE observable:** A DEV write leaves STABLE’s corresponding persisted state unchanged.
   - **blocked_by:** `[FR-DI]`
   - **Instrument:** Resolver tests plus packaged-process/storage observation; no Playwright.
   - **Guards:** No silent rewriting of explicit data-directory overrides; no stable-data migration.
   - **Trap:** Startup uses `build_state_with(None)`; changing the bundle identifier alone does not select the Hylla database root.

3. **FR-GW — Open the graph window [BLOCKING]**
   - **Objective:** Connect a discoverable desktop action to the existing graph entry.
   - **Paths:** `app/src/app/App.tsx`, `app/src/modules/command-palette/commands.ts`, `app/src/modules/hylla/openHyllaWindow.ts` (new), `app/src-tauri/src/lib.rs`, **`app/src-tauri/capabilities/default.json`**, `app/src-tauri/capabilities/desktop.json`, `app/tests/desktop/graph-window.*` (new).
   - **ONE observable:** Activating Graph opens or focuses the capability-authorized `graph.html` window.
   - **blocked_by:** `[]`
   - **Instrument:** Component action test, Rust opener checks, actual desktop activation.
   - **Guards:** No duplicate windows; no unauthorized window label; no arbitrary URL opener.
   - **Sharpest paths trap:** The capability file belongs in this droplet, not a later cleanup.

4. **FR-GM — Graph desktop mount [BLOCKING]**
   - **Objective:** Validate the existing graph page inside the opened desktop window.
   - **Paths:** `app/src/features/graph/main.tsx`, `app/src/features/graph/GraphPage.tsx`, `app/graph.html`, `app/vite.config.ts`, `app/tests/desktop/graph-render.*` (new).
   - **ONE observable:** The desktop graph window renders the existing navigable Cosmos view against a declared populated corpus.
   - **blocked_by:** `[FR-GW]`
   - **Instrument:** Playwright required for canvas, breakpoints, accessibility and visible errors; desktop observation also required.
   - **Guards:** No HTTP-only proof credited as desktop evidence; no empty fixture credited as graph navigation.
   - **Scope note:** The React mount already exists; change it only where desktop execution exposes a defect.

5. **FR-GI — Graph actions cross real IPC [BLOCKING]**
   - **Objective:** Prove existing graph interactions invoke their registered desktop commands.
   - **Paths:** `app/src/lib/hylla/client.ts`, `app/src/lib/hylla/transport.ts`, `app/src/features/graph/`, `app/src/features/trust/`, `app/src-tauri/src/hylla.rs`, `app/src-tauri/src/trust.rs`, `app/tests/desktop/graph-ipc.*` (new).
   - **ONE observable:** An action-to-command trace from the running desktop reaches real storage through IPC.
   - **blocked_by:** `[FR-GM, FR-DD]`
   - **Instrument:** Desktop IPC integration; component tests for argument wiring. No additional Playwright for payload properties.
   - **Coverage:** Graph view, search, detail, stats, head, ingest, coverage, trust check/set, and artifact listing.
   - **Guards:** No mocked invoke credited as desktop proof; no ingest after trust denial; no new backend capability.

6. **FR-KW — Open the kanban window [BLOCKING]**
   - **Objective:** Connect a discoverable desktop action to the existing kanban entry.
   - **Paths:** `app/src/app/App.tsx`, `app/src/modules/command-palette/commands.ts`, `app/src/modules/hylla/openHyllaWindow.ts`, `app/src-tauri/src/lib.rs`, **`app/src-tauri/capabilities/default.json`**, `app/src-tauri/capabilities/desktop.json`, `app/tests/desktop/kanban-window.*` (new).
   - **ONE observable:** Activating Kanban opens or focuses the capability-authorized `kanban.html` window.
   - **blocked_by:** `[FR-GW]` — reuse the opener seam and serialize overlapping edits.
   - **Instrument:** Component/Rust checks plus actual desktop activation.
   - **Guards:** No duplicate windows; no unauthorized window label.

7. **FR-KM — Kanban desktop mount [BLOCKING]**
   - **Objective:** Validate the existing board against desktop workflow-event IPC.
   - **Paths:** `app/src/features/kanban/`, `app/kanban.html`, `app/vite.config.ts`, `app/src/lib/hylla/client.ts`, `app/tests/desktop/kanban-render.*` (new).
   - **ONE observable:** The desktop board renders the run represented by declared persisted workflow events.
   - **blocked_by:** `[FR-KW]`
   - **Instrument:** Playwright for rendering/accessibility/errors; desktop IPC observation for event retrieval.
   - **Guards:** No seeded events presented as proof of production workflow execution; no workflow runner invented.

8. **FR-PT — Preserve prompt group across the client seam [BLOCKING]**
   - **Objective:** Carry the complete prompt key through TypeScript and both transports.
   - **Paths:** `app/src/lib/hylla/types.ts`, `app/src/lib/hylla/client.ts`, `app/src/lib/hylla/client.test.ts`, `app/src/settings/sections/PromptTemplatesSection.tsx` for required call-site changes.
   - **ONE observable:** A named-group prompt operation retains its exact `(prompt_group, node_type, action)` identity across the client boundary.
   - **blocked_by:** `[]`
   - **Instrument:** Type checking and transport argument/response tests; no Playwright.
   - **Guards:** No omitted group on targeted writes/deletes; no invalid-group coercion; no changing all-group listing into implicit default-only listing.

9. **FR-PE — Edit the selected prompt profile [BLOCKING]**
   - **Objective:** Make list identity, drafts, collision checks and mutations use the complete key.
   - **Paths:** `app/src/settings/sections/PromptTemplatesSection.tsx`, adjacent component test (new), `app/tests/e2e/settings-prompts.spec.ts`, `app/tests/desktop/prompt-profile.*` (new).
   - **ONE observable:** Editing one of two profiles sharing a node-type/action pair changes only the visibly selected profile after reload.
   - **blocked_by:** `[FR-PT, FR-DD]`
   - **Instrument:** Component tests for identity/collision/delete behavior; Playwright for visible distinction and accessibility; desktop IPC/storage round-trip.
   - **Guards:** No duplicate React identities; no cross-group collision; no default-row mutation from a named-profile edit or delete.

10. **FR-CQ — Request concept groups [MAJOR]**
    - **Objective:** Replace the graph request’s hardcoded exclusion with explicit view state.
    - **Paths:** `app/src/features/graph/useGraphData.ts`, `app/src/features/graph/store.ts`, adjacent tests.
    - **ONE observable:** Enabling concept-group state produces a graph request with `include_concept_groups: true`.
    - **blocked_by:** `[]`
    - **Instrument:** Hook/component request test; no Playwright.
    - **Guards:** No stale response replacing newer view state; no concept generation added.
    - **Scope:** The artifact-count request in `useArtifacts.ts` need not request groups merely because the graph does.

11. **FR-CV — Display returned concept groups [MAJOR]**
    - **Objective:** Expose the existing group DTO through a graph control and group presentation.
    - **Paths:** `app/src/features/graph/GraphPage.tsx`, `app/src/features/graph/ConceptGroupsPanel.tsx` (new), adjacent component test, `app/tests/e2e/concept-groups.spec.ts` (new).
    - **ONE observable:** Enabling groups displays returned group membership for the selected graph scope.
    - **blocked_by:** `[FR-CQ, FR-GM]`
    - **Instrument:** Component mapping test plus Playwright for rendering, accessibility and errors; desktop execution verifies the IPC leg.
    - **Guards:** No fabricated membership; no hidden request failure; no new backend capability.

**Developer rulings / unresolved gates**

- **BLOCKING — Desktop rendering instrument:** The inspected Playwright configuration launches HTTP/Vite. A usable desktop automation attachment has not been demonstrated. The orchestrator must identify an approved native instrument or rule on the proof method; these droplets must not claim desktop coverage from browser results. No listening bridge is authorized.
- **MAJOR — Workflow/route scope:** Their registered commands exist and the frontend searches found no callers. FR’s acceptance does not explicitly require these editors. Decide whether to add separate workflow-definition and route-declaration round-trip droplets. Do not expand this into workflow execution or add callers merely to eliminate dead-command counts.
- **MAJOR — Data-root identity:** `HYLLA_APP_ID` is `io.hylla.app`, while the bundle identifier is `app.hylla`. Preserve existing stable data while resolving DEV isolation; any canonical-root migration needs an explicit ruling.
- **MINOR — Command count:** “Eight … and the trust pair” is inconsistent arithmetic. Use FR-GI’s explicit command inventory.
- The rename comment conflicts with your current exclusion; this plan follows the current instruction and excludes renaming.

Every droplet changing a Tauri command or public fe-api signature owes its own `cargo check --manifest-path app/src-tauri/Cargo.toml --all-targets` and Tauri suite. Serialize Cargo-backed Playwright startup with other Cargo work; a target directory alone does not eliminate package-cache contention.

No files changed, no tests launched, no sockets bound. Final `git status --short` matched the initial three pre-existing entries.
