# Constitution detail — §9 FE rules (Tauri + React + Playwright)

> Detail tier of `HYLLA.md`, same authority. `HYLLA.md` §9 states each rule in brief and points here;
> "this file" below means the constitution. Read this before any FE, graph-view or Playwright work.

- **RULE ZERO BINDS EVERY BULLET BELOW**: a surface is written for a dyslexic reader, and nobody
  accepts one they have not run and looked at. A recorded Playwright run is necessary and NOT
  sufficient — the screenshots are read, and wording and density are judged.
- FE QA = Playwright vs REAL backend (never binding-less standalone Vite — silent false-PASS).
  Orch passes live-backend URL into FE spawns. Verdict ≠ pass without recorded Playwright run.
- **PICK THE NARROWEST INSTRUMENT THAT CAN SEE THE PROPERTY. PLAYWRIGHT IS FOR WHAT RENDERS.**
  A property that is NOT visual — an MCP tool contract, search or graph-stats output, ingest, GDD,
  an audit row — is proven by driving the REAL BINARY over stdio from a Rust integration test
  (`crates/hylla-cli/tests/serve_audit_wired.rs` is the worked example). That runs in the normal
  cargo suite: no browser, no port, no devserver, no HMR, and it escapes the e2e tier's measured
  structural flake — `playwright.config.ts` self-builds the devserver with no `CARGO_TARGET_DIR`, so
  ANY concurrent cargo agent takes the package-cache lock and the webServer times out, presenting as
  a viewport-specific FE defect. **Playwright REMAINS REQUIRED, and is the only instrument that can
  see, anything about rendering: the three breakpoints, a11y, the Cosmos graph canvas, and visible
  error surfaces.** *This is a rule about INSTRUMENT CHOICE FOR NEW WORK. No existing spec has been
  audited for portability and NONE has moved; a spec migrates only after someone checks it does not
  depend on the browser path, one at a time.*
- **A DEVSERVER TEST PROVES NOTHING ABOUT THE DESKTOP APP.** The devserver leg is HTTP; the Tauri leg
  is IPC. Both remain workspace-blind (`Cargo.toml:5` excludes `app/src-tauri`), so a change to a
  `pub` fe-api signature or to a Tauri command needs its own `--manifest-path app/src-tauri` check
  and suite — neither Playwright nor a stdio probe covers it.
- Error surfaces: assert `[role="alert"]`/`[data-tone="error"]`, not just console.
- Graph view = a PROPER navigable knowledge-graph rendering (WebGL-grade, D2): fast layout +
  pan/zoom/select/expand nav at real corpus scale (thousands of nodes), NEVER empty/fixture
  states; research real React/WebGL graph stacks FIRST + pick best — right deps > small bundle
  (size-limit bump authorized); NEVER port the old Solid renderer. **Renderer RULED =
  `@cosmos.gl/graph` GPU (DL-95/96), and DL-323 item 3 RULED the move to `3.4.1` — a ruling to bump,
  NOT a landed pin: the shipped pin and the scale spec's expected version are what the bytes say, and
  the candidate still owes its §2 freshness verification. The same ruling requires the scale-capture
  spec to take the candidate version as input, compared against the retained 3.3.0 baseline on the
  DL-104 fixture.** Speed/size numbers here = DL-110/DL-111 measured
  goals + regression telemetry, NEVER MVP acceptance, merge, or capability vetoes; the
  outstanding cold-interaction miss is governed by DL-111, not a veto. Perf claims require a
  PRESERVED raw capture against the live devserver's real declaration view — a claimed
  measurement with no retained artifact is not evidence; measurement runs use the isolated
  durable-output path so artifacts survive (DL-107/DL-108). Fixture authority = DL-104's
  developer-ratified versioned post-E4C-0 fixture (resolves DL-103's legacy-fixture migration
  stop). DL-105: Vite 8 must explicitly select `gl-bench`'s shipped ESM entry — never its UMD
  browser entry. DL-106 = config-backed repeat authority. FE3c-B owns the one-owner accessible
  fold UX across mobile/exact-768/desktop, incl. cycle-safe folded-root visibility + renderer
  identity/index/position locks. **FE3c-C→FE3d remains serial on GraphCanvas.**
- New per-algorithm model-setting rows use atomic create-only storage semantics end-to-end
  (settings DB → Tauri/HTTP → client/UI); edit retains explicit upsert. A stale UI list is only
  a UX preflight and can NEVER authorize overwrite. Independent SQLite writers may receive
  BUSY/LOCKED before the atomic insert reaches conflict resolution; the storage boundary retries
  ONLY those non-negative primary-code families within a bounded eight-execution budget, then
  fails loud. It NEVER retries unrelated errors or converts a lock into overwrite authority.
  Em4f owns a self-built real devserver, per-worker on-disk DB, restart proof, native CORS,
  exact child/port cleanup (DL-118).
- Keep terax's JS size-limit values measured locally as regression tripwires. The nested
  `app/.github/workflows/ci.yml` is reference/local workflow configuration, NOT loaded by root
  GitHub Actions; root hosted CI currently does not run `pnpm size`. Any miss follows DL-111
  review/rebaseline and does not veto justified capability.
