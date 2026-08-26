# The corpus manifest — every markdown candidate, IN or OUT, with the rule

> Naming paths without a deterministic boundary makes corpus completeness undecidable. This file is
> the boundary. **42 candidates, 27 IN, 15 OUT, nothing unaccounted for.**
>
> Enumeration command, re-runnable:
> `ls *.md; find docs -name "*.md" -not -path "docs/archive/*"; find packaging -name "*.md"; find app -maxdepth 1 -name "*.md"`
>
> `docs/archive/` is excluded wholesale as HISTORICAL per DL-203 — a dated directory rule with a
> ratified basis. **Every other exclusion below is PER-FILE and states a CONTENT rule.** `.claude/`,
> `.codex/`, `.claude-transfer/`, `vendor/`, `target/`, `graphify-out/` are tooling state, not
> project documents. `app/` subdirectories below depth 1 are vendored terax source, not documents.

## IN — 27 files, 17 lanes

| file | lane |
|---|---|
| `SPEC.md` | `DC-R1` |
| `docs/HANDOFF.md` | `DC-R2` |
| `HYLLA.md` | `DC-R3` |
| `docs/CASCADE_METHODOLOGY.md`, `docs/cascades/FORMAT.md` | `DC-R4` |
| `docs/DEFERRED.md` | `DC-R5` |
| `docs/ARTICLES.md` | `DC-R6` |
| `docs/MVP_EXECUTION_PLAN.md` | `DC-R7` |
| `docs/PLATFORM_VISION.md` | `DC-R8` |
| `docs/DEPENDENCIES.md` | `DC-R9` |
| `docs/evidence/SPECNEW_DRAFT_R1..R5.md` (5 files) | `DC-R10` |
| `README.md`, `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md` | `DC-R11` |
| `docs/research/PAPER_PARSING_RESEARCH.md`, `docs/dep-digests/bage.md`, `docs/evidence/VENDOR_TERMS_cc-legal_2026-08-09.md` | `DC-R12` |
| `docs/MVP_DECISIONS_LOG.md` (DL-1…DL-76, `:1-1765`) | `DC-R13` |
| `docs/MVP_DECISIONS_LOG.md` (DL-77…DL-155, `:1766-4268`) | `DC-R14` |
| `docs/MVP_DECISIONS_LOG.md` (DL-156…DL-199, `:4269-6702`) | `DC-R15` |
| `docs/MVP_DECISIONS_LOG.md` (DL-200…DL-237, `:6703-8275`) | `DC-R16` |
| `app/AGENTS.md`, `app/CLAUDE.md`, `app/ROADMAP.md`, `packaging/lagom/README.md` | `DC-R17` |

## OUT — 15 files, each with its exclusion RULE

| file | rule | rationale |
|---|---|---|
| `CLAUDE.md` | pure cross-reference | 10 bytes, `@HYLLA.md`. Carries no independent claim; `HYLLA.md`'s own header says it holds no independent rules |
| `docs/cascades/cg-rename.md` | cascade machinery | LEGACY-IN-PLACE node table, cascade skill §7 — converted only when next touched, NEVER in a sweep |
| `docs/cascades/d2-5.md` | cascade machinery | same |
| `docs/cascades/d2-alpha.md` | cascade machinery | same. Also the source of the live global-id collision record at `:22-24` |
| `docs/cascades/emb2.md` | cascade machinery | same |
| `docs/cascades/self-loop-guard.md` | cascade machinery | same |
| `docs/cascades/01-2026-08-09-t0-eviction.md` | cascade machinery | converted to a pointer already |
| `docs/cascades/04-2026-08-24-doc-consol/CLAIM_SCHEMA.md` | this cascade's own artifact | created by this cascade; inventorying it is circular |
| `docs/cascades/04-2026-08-24-doc-consol/CORPUS_MANIFEST.md` | this cascade's own artifact | same rule. **This row exists because the file omitted ITSELF, so its count read 32 against a real enumeration of 33** |
| `app/TERAX.md` | vendored terax, self-declared | `:3-5` — "the vendored Terax architecture reference for Hylla's `app/`, not the Hylla product constitution. Read root `HYLLA.md` … they win on every" conflict |
| `app/README.md` | vendored terax, self-declared | upstream terax product README; `<h1>Terax</h1>` at `:3` |
| `app/SECURITY.md` | vendored terax | upstream terax policy; root `SECURITY.md` is the Hylla one and is IN via `DC-R11` |
| `app/CONTRIBUTING.md` | vendored terax | same shape |
| `app/CODE_OF_CONDUCT.md` | vendored terax | same shape |
| `app/VENDORED_FROM.md` | provenance record | 12 lines recording the terax `v0.8.5` vendoring event; a fact about the fork, not a claim about Hylla |

## Four inclusions decided rather than argued

`docs/cascades/FORMAT.md` is IN. The dev scoped out cascade NODE RECORDS as working machinery; the
format AUTHORITY is a different thing, and excluding it would guarantee a KNOWN duplicate never
reaches the merge: the one-file-per-node rule, its prior-art reasoning, and the line "The directory
listing IS the index" live verbatim in BOTH `docs/cascades/FORMAT.md:14-18` and
`docs/MVP_DECISIONS_LOG.md:7169-7178` — while that DL calls FORMAT.md "the single home for the field
set". That is the exact drift this cascade exists to find.

`CODE_OF_CONDUCT.md` and `docs/evidence/VENDOR_TERMS_cc-legal_2026-08-09.md` both pass the
`CLAIM_SCHEMA.md` inclusion test — the first carries published-process claims, the second carries
dependency/authentication/legal-choice claims. Both are small. They are INCLUDED rather than
excluded-by-argument, because an arguable exclusion is exactly how a corpus boundary rots.

**`app/AGENTS.md` is IN, and it is why the wholesale `app/` rule had to go.** Three lines, and line 1
instructs the reader to "obey `../AGENTS.md`" — a file deleted in `6ac05f3f` whose recreation
`HYLLA.md`'s header expressly forbids. A live directive pointing at a forbidden, nonexistent file is
precisely the contradiction class this cascade hunts, and a directory-level exclusion hid it.

**`app/ROADMAP.md` is IN despite being vendored**, because it carries a `## Planned` backlog at
`:100`. Its own `:3-4` says it is the upstream terax roadmap and "does not set Hylla acceptance
policy" — so `DC-R17` classifies its claims against TERAX and records that self-declaration as a
claim in its own right. The dev's scope is ALL planning documents; a document that plans for the
vendored app is adjudicated, not assumed away.

**`packaging/lagom/README.md` is IN.** It was OUT as a "shipped packaging artifact", but `:84-85`
assigns future work — "G12b will replace it with a live-registry-derived lock before dogfood" — and
`:20` marks a shipped profile "non-operational legacy projection pending WFAUTH-2/3 + G12b". Those
are `modality: WILL` planning claims regardless of which directory the file sits in.
