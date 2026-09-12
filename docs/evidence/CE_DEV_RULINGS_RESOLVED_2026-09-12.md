# DEV-RULING holds resolved — cascade 50

All three `DEV-RULING-*` holds carried in this cascade's `unknowns` are RESOLVED by the developer,
2026-09-12. A node still treating any of them as open is acting on stale information.

## DEV-RULING-SURFACE-KIND — RESOLVED, and its premise was wrong

Two parts.

**The skiplist is a USER DECLARATION, not a compiled constant.** Hylla does not decide for the user
what to ingest; it does what the user configures. `crates/hylla-ingest/src/skiplist.rs` holds
`SKIPPED_FILENAMES` (:17), `SKIPPED_DIRS` (:37) and `SKIPPED_EXTENSIONS` (:53) as `const &[&str]`
with no settings override reachable anywhere; `walker.rs:78` is the sole production caller. That is a
HARDCODES-NOTHING violation under DL-196/DL-197 — a compiled constant a user cannot override by
declaration is a violation even when its VALUE is the one we want, and these values are. They become
a shipped DEFAULT DECLARATION the user can edit.

**For the Hylla repo and for contributors: SKIP LOCKFILES.** Measured: `Cargo.lock` 6,186 lines /
450 KB / 575 packages; `app/src-tauri/Cargo.lock` 915 packages; `app/pnpm-lock.yaml` 12,311 lines /
145 KB / 1,216 entries. The file CONTENT is machine-generated and near-identical line to line, so
under DL-320 splitting would mint thousands of near-duplicate vectors competing for rank against real
answers. The DERIVED `deps.Package` graph was weighed separately: its live consumer is the registered
`trace-dependencies` skill (`crates/hylla-mcp/src/tools/skill.rs:756`), which does bounded BFS over
`depends_on` plus the `deps/ci-workflow-exposure` join. It does not earn its keep here because
`.github/` contains ZERO vulnerability scanners — no OSV-Scanner, Trivy, zizmor or govulncheck — so
the cross-surface vulnerability JOIN has no SARIF producer to join.

**RE-EVALUATION TRIGGER (event-based):** if a vulnerability scanner lands in `.github/`, the
`deps.Package` graph becomes the join target and this hold is revisited.

**THE PREMISE WAS WRONG IN BOTH DIRECTIONS.** Lockfiles are neither simply skipped nor ingested as
CODE-or-DOCUMENT: `walker.rs:78` skips them from the structural walk while
`crates/hylla-ingest/src/surfaces/lockfile.rs` deliberately picks them back up, minting a
`build.Lockfile` whole-file node and, for Cargo only, the package graph. Pnpm mints the node with no
graph; Npm has no intra-lock edge walker.

## DEV-RULING-CODE-NO-SUMMARY — RESOLVED

There are THREE declared ingest modes: **structural**; **enrichment** (embeddings, no summaries); and
**full** (embeddings and summaries). The embedding target follows WHAT THE INGESTION CALL DEMANDS, and
anything that breaks fails LOUDLY.

- full mode: a code node embeds its summary.
- enrichment mode: no summaries exist by declaration, so the code node embeds its own content.
- structural mode: nothing is embedded, and nodes plus artifact metadata say so.

A code node that reaches an embedding-enabled path in a mode that PROMISED it a summary and has none
is a broken invariant and HARD-FAILS naming the node. It never silently degrades, never generates a
summary inside ingest, and never publishes a vector-less node while claiming to be embedding-enabled.
This is HARDCODES-NOTHING consistent: the mode is DECLARED by the caller and Hylla enforces it.

**OWED, not yet applied:** DL-319's clause "CODE embeds its SUMMARY, never its raw content" is written
as unconditional and must be amended to scope that to FULL mode and to state enrichment-mode
behaviour, or the ruling and the record contradict each other.

## DEV-RULING-CONCEPT-SUMMARY — RESOLVED

YES — the always-embedded-summary clause COVERS the concept representation, BY PROVENANCE rather than
by which struct field holds the bytes. Byte-verified: `crates/hylla-concept/src/mint.rs:147` sets
`content: Some(concept.summary.to_string())` with `enrichment: None`, so those bytes ARE the grounded
concept summary and the content field is an implementation choice, not a reclassification.

A concept node is embedded under the summary rule, and no code path may skip it because its
`enrichment` is `None`. DL-320 item 3 is a fixed developer-ruled exception precisely so a summary is
never silently dropped; deciding by field would have dropped every concept node out of the vector
index while the embeddings prefilter is exactly what concept mapping depends on.

**OWED:** because this covers the representation it requires PRODUCER edits, so the orchestrator must
add the concept producer and public-test landing paths to `CE-V` and `CE-V-CONCEPT` BEFORE any builder
is dispatched at it. No unauthorized path is silently treated as editable.
