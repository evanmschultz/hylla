# Constitution detail — §3 quality bar

> Detail tier of `HYLLA.md`, same authority. `HYLLA.md` §3 states each rule in brief and points here;
> "this file" below means the constitution. Read this before judging a numeric target, planning
> acceptance evidence, or running G12.

Every change judged against ALL of these, not just "it works":

**Product-priority + optimization rule (DL-111; shared single source):** make intended
functionality work end to end; make it correct, data-safe, secure; make it usable, visually
sound, professionally finished; preserve useful bounded parallelism; THEN optimize exact
latency, frame rate, artifact size. Performance stays first-class: this rule does NOT excuse
avoidable slowness, waste, unbounded work, or serial designs. Numeric binary/bundle-size,
startup/load, camera/paint, FPS values = measured goals + regression telemetry, **not**
immutable MVP needs, fixed-value merge/capability vetoes, or automatic stop triggers.
Existing tripwire commands MAY hold a checkpoint red until the miss is reviewed and either
corrected or explicitly rebaselined; they do NOT make the old number permanent. Binary size is the
exception: it is reported and never fails a gate (DL-401). Honest measured
rebaseline is valid when justified by required functionality, correctness, security, UX, or
useful parallelism. Marginal Cosmos load/render misses acceptable at MVP under that process.
NEVER delete capability, weaken correctness/security, degrade UX, or serialize useful work
merely to hit an optimization number. Only a NEW, specific developer ruling may make a numeric
threshold an immutable blocker, and that ruling MUST name the correctness, safety, or
reliability reason. Other files may record targets + evidence but may NOT override this
paragraph.

- **Correctness**: invariant-locking tests for core subsystems (storage apply/versioning, GDD
  anchors, MCP contract, enrichment gates, concept registry). Acceptance + semantic claims
  require the real storage adapter, real bage, real-data fixtures, and real configured models where
  model behavior is the subject. Supporting tests may use faithful port doubles locked by the shared
  contract suite, deterministic fault injection, protocol fixture servers, observation-only
  recorders; NONE may be sole evidence for real-adapter/model semantics.
  **TESTS FOLLOW EACH ECOSYSTEM'S ESTABLISHED PRACTICE (DL-435):**
  - Each tier follows its ecosystem's documented practice, cited from that ecosystem's own docs at
    the pinned version: Rust (unit tests beside the code, integration tests through the public
    interface), the TypeScript testing library in use, and Tauri (its documented boundary mock for
    front-end tests, and a real-app tier).
  - Something Hylla builds is never proven ONLY through a stand-in. A stand-in is for a thing
    outside Hylla, and it sits at the true boundary.
  - A test that cannot run reports SKIP. It never reports a pass.
  - A tier against the real external thing exists for each stand-in, and a gate RUNS it.
  - Each lane converts the tests of every package it touches, whole (DL-566, strengthening DL-436
    item 1). How often the real tier runs is open.
  *Broken if: a new test mocks a Hylla module that could be run for real; a skipped test counts as a
  pass; a real tier exists that no gate runs.*
- **G12 fresh-dogfood acceptance**: mandatory G12 milestone allocates a NEW dedicated
  `HYLLA_DATA_DIR`, starts w/ empty current-schema corpus/settings/audit DBs, empty blob store,
  empty explicitly-configured GDD WAL dir — never migrated, copied, or reused prior
  dogfood/FE3b state. Manifest resolved root, corpus, settings, blobs, audit, GDD WAL,
  provenance; force MCP ingest `blob_root` to that exact blob dir; seed only manifest-declared
  settings. Deleting the separately named legacy dogfood DB = distinct preflight: quiesce every
  process/connection touching Hylla state; require exact canonical/`lstat` identity,
  regular-file type, device/inode, link count, byte size, SHA-256 all matching a reviewed
  deletion manifest before removing that file + separately verified sidecars. NEVER infer a
  deletion target from a generic corpus override; NEVER delete the versioned FE3b fixture.
  Current exact authority = `docs/fixtures/G12_LEGACY_DOGFOOD_DELETE.json`. Rebuild from raw
  sources using (a) reproducible disposable real Git fixture whose recipe predetermines file
  bytes/modes, parent topology, object format, identities, timestamps/timezones, refs, generator
  version/seed, ordered clean checkouts/ingests, asserted hashes; (b) raw versioned
  papers/books/ebooks w/ source hashes, DOI/edition labels, document-kind/format routing,
  expected ingest facts. PR1a/b/c must FIRST prove every required
  code/document/paper/book/ebook/concept prompt is current, sense-safe where applicable, and
  consumed by a production call path — registry presence alone ≠ acceptance. Persist settings
  seeds, effective prompt source/body hash/version, model/provider IDs, output provenance in the
  G12 evidence manifest. NCA-2/3/4 must FIRST make every native Hylla MCP call/result lifecycle
  durable at the server boundary; WF5C then locks the generated profile/inventory + composes
  denial + canary + durable-row evidence. Applies to direct GDD AND every other Hylla
  workflow/agent path. Pinned inventory proves shell/exec/raw-Git surfaces absent; deterministic
  canary proves read-only sandbox enforcement; acceptance requires ZERO forbidden successful
  mutations + the complete successful GDD-MCP call stream.
- **Performance + parallelism**: bounded concurrency (limiter/JoinSet), cursor-drained reads, no
  unbounded fire-and-forget; pursue responsive behavior + preserve useful parallelism, applying
  the DL-111 product-priority rule to exact numeric targets.
- **Hardening**: reduced attack surface; capability-scoped sandbox for hooks; fenced untrusted
  content; typed input validation at every parse boundary (SARIF/PDF/MCP/config); no secrets in
  config (env overrides); see `SECURITY.md`. Known host-crash bands = safety constraints, not
  optimization targets: QJS1 must fail-loud reject quickjs-ng's proven `memory_bytes` crash band
  until an audited upstream fix removes it.
- **Size**: a small, fast binary is a CONSEQUENCE of good YAGNI code — never a gate (DL-401,
  DL-111).
  - Binary size is REPORTED on every gate run — the size and the biggest growth — and never fails
    one. The number is information, not a veto.
  - What MUST fail (DL-401 item 2): a dependency declared but unused, and two versions of the same
    crate in one build, each unless a `WHY` beside the entry records the reason.
  - Nothing is cut for size without the developer.
  - The JS bundle has no size limit (DL-446).
  - Which gate runs each of these checks is state: read `ci_steps()` in `xtask/src/main.rs` and
    `steps()` in `xtask/src/ci_job.rs`.
- **SEEK THE SIMPLEST SOLUTION, AND TEST THE EDGE INSTEAD OF DESIGNING AROUND IT (dev-ruled
  2026-09-10).** Before proposing a mechanism, ask: **would the simple thing work, and is the real
  answer a TEST rather than a design?** Most "we must make this unreachable" instincts are a missing
  test wearing a costume. Example: a test hatch that builds an embedder with NO timeout needs a SHORT
  timeout plus a test that watches it fire and escalate — not a documented gap, a seam redesign, or
  a narrowed feature.
  **WHAT "TEST THE EDGE" MEANS HERE, because it is the operative half:** test the NORMAL path, the
  EDGE, and the PRACTICAL edge cases — for a bounded embedder that means watching the backoff run,
  watching a timeout actually TRIGGER, and watching that failure ESCALATE TO THE TOP and fail loud.
  **A guarantee nobody has watched fail is not a proven guarantee**, however good the type signature
  is; a type stops the bad state being CONSTRUCTED, and only an executed test shows what happens when
  the world produces it anyway. *Broken if: a timeout or refusal path with no test that observes it
  firing end to end; a design proposed where a test would have settled the question.*
  **THE ORDER IS FIXED, AND THE ESCALATION IS THE DEVELOPER'S (dev-ruled 2026-09-23):**
  **1. THE SIMPLE, OBVIOUS THING FIRST** — including a tool, flag or setting that already exists;
  a disabled feature is a setting to change, never a reason to write code (DL-366).
  **2. TEST IT AND PROVE IT.** Run it, watch it work or watch it fail; a claim is not a proof.
  **3. ONLY IF IT DOES NOT WORK, BRING THE DEVELOPER THE CREATIVE OPTIONS** — state what you tried,
  what it did, and the options with a recommendation. **Do not reach for the clever mechanism on your
  own.** *Broken if: a novel mechanism built without the obvious one having been tried and its
  failure shown; a creative redesign adopted without the developer being asked.*
- **Architecture**: smallest concrete design; YAGNI restrains speculation, NOT the spec —
  fully-planned spec'd features get their designed structure completely; traits-as-ports ONLY at
  real seams (≥2 impls existing or SPEC-planned: storage, LLM, parser); fail-loud ALWAYS (no
  silent precedence/shadowing/default-coercion); always lean clean + consistent end-states.
- **A THROWAWAY CLAUDE CODE SESSION STARTED TO TEST HYLLA IS ENDED, AND ITS TRANSCRIPT DELETED,
  WHEN THE TEST ENDS.** Such sessions show in the developer's claude.ai and can hold secrets.
  *Broken if: a test session or its transcript is left behind after its test.*
