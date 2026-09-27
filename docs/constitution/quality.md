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
immutable MVP needs, fixed-value merge/capability vetoes, or automatic `FINDING+STOP` triggers.
Existing tripwire commands MAY hold a checkpoint red until the miss is reviewed and either
corrected or explicitly rebaselined; they do NOT make the old number permanent. Honest measured
rebaseline is valid when justified by required functionality, correctness, security, UX, or
useful parallelism. Marginal Cosmos load/render misses acceptable at MVP under that process.
NEVER delete capability, weaken correctness/security, degrade UX, or serialize useful work
merely to hit an optimization number. Only a NEW, specific developer ruling may make a numeric
threshold an immutable blocker, and that ruling MUST name the correctness, safety, or
reliability reason. Other files may record targets + evidence but may NOT override this
paragraph.

- **Correctness**: invariant-locking tests for core subsystems (storage apply/versioning, GDD
  anchors, MCP contract, enrichment gates, concept registry). Acceptance + semantic claims
  require real libsql, real bage, real-data fixtures, and real configured models where model
  behavior is the subject. Supporting tests may use faithful port doubles locked by the shared
  contract suite, deterministic fault injection, protocol fixture servers, observation-only
  recorders; NONE may be sole evidence for real-adapter/model semantics. Env-gated tiers report
  SKIP, never false PASS.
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
- **Size**: small-ish fast binary as a CONSEQUENCE of good YAGNI code — never a gate blocking
  needed capability (dev-ruled 2026-07-13, clarified by DL-110/DL-111). Q3 + client checks =
  measurement tripwires that may hold a checkpoint red pending explicit review/rebaseline, not
  immutable MVP or fixed-value merge vetoes. Current measured goals: full CLI ≤46 MiB (DL-400,
  rebaselining DL-314), slim sidecar ≤22 MiB (re-baseline at Q4); JS bundle keeps
  measured size-limit goals — bumping/rebaselining them for justified graph capability is
  AUTHORIZED. Honest floor ~20 MiB (libsql-ffi + rustls + tree-sitter — deliberate); no vanity
  chasing.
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
