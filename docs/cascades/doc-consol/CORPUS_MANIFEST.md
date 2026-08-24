# The corpus manifest — every markdown candidate, IN or OUT, with the rule

> Plan-QA finding 6: naming twenty paths without a deterministic boundary makes corpus completeness
> undecidable. This file is the boundary. **33 candidates, 23 IN, 10 OUT, nothing unaccounted for.**
>
> Enumeration command, re-runnable:
> `ls *.md; find docs -name "*.md" -not -path "docs/archive/*"; find packaging -name "*.md"`
> `docs/archive/` is excluded wholesale as HISTORICAL per DL-203. `.claude/`, `.codex/`,
> `.claude-transfer/`, `app/`, `vendor/`, `target/`, `graphify-out/` are not project documents.

## IN — 23 files, 15 lanes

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
| `docs/MVP_DECISIONS_LOG.md` (DL-1…DL-76) | `DC-R13` |
| `docs/MVP_DECISIONS_LOG.md` (DL-77…DL-155) | `DC-R14` |
| `docs/MVP_DECISIONS_LOG.md` (DL-156…DL-234) | `DC-R15` |

## OUT — 10 files, each with its exclusion RULE

| file | rule | rationale |
|---|---|---|
| `CLAUDE.md` | pure cross-reference | 10 bytes, `@HYLLA.md`. Carries no independent claim; `HYLLA.md`'s own header says it holds no independent rules |
| `docs/cascades/cg-rename.md` | cascade machinery | LEGACY-IN-PLACE node table, cascade skill §7 — converted only when next touched, NEVER in a sweep |
| `docs/cascades/d2-5.md` | cascade machinery | same |
| `docs/cascades/d2-alpha.md` | cascade machinery | same. Also the source of the live global-id collision record at `:22-24` |
| `docs/cascades/emb2.md` | cascade machinery | same |
| `docs/cascades/self-loop-guard.md` | cascade machinery | same |
| `docs/cascades/t0-eviction.md` | cascade machinery | converted to a pointer already |
| `docs/cascades/doc-consol/CLAIM_SCHEMA.md` | this cascade's own artifact | created by this cascade; inventorying it is circular |
| `docs/cascades/doc-consol/CORPUS_MANIFEST.md` | this cascade's own artifact | same rule. **This row exists because the file omitted ITSELF, so its count read 32 against a real enumeration of 33** |
| `packaging/lagom/README.md` | shipped packaging artifact | describes a lagom profile directory that ships with the product; not a planning source |

## Three inclusions decided rather than argued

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
