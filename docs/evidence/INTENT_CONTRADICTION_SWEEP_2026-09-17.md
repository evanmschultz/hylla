# Docs and records swept against the ingest intent (2026-09-17)

Read-only sweep, landed from its hand-back. Intent checked: (a) cross-file edges mainly from LSP,
server detected and missing server fails loud; (b) per-language ingest with levels above the file;
(c) root-relative path ids; (d) bottom-up summaries, containers embed only their summary; (e) small
nodes graph-only by declared rule.

## Supporting

DL-345 states (a)-(e) almost verbatim but is cited nowhere else. DL-250 (LSP required, owes a plan
unit consuming `Resolution::Ambiguous`); DL-40 (BYO servers, missing = typed scream for GDD, static
resolver is only the fallback tier); DL-217 (summary accumulates from children and dependencies);
DL-321; DL-297 (package and project have their own summary bodies); DL-298 (semantic kinds, unknown
grammar kind fails loud); DL-319 item 5 and DL-320 item 3 (code embeds its summary; a summary is always
embedded); DL-337 item 5 (LSP replaces static for server-resolved languages). HYLLA.md
`:377-378`, `:39`, `:88`, `:145-150`; SPEC INV-191, INV-065, INV-067, INV-090, the two-ids invariant;
DEFERRED RM19; cascade 52 LI-v2 (a real-server lane fails when its server is absent).

## Contradicting

- **(a):** SPEC INV-183 ("A missing language server degrades EDGES, never NODES ... filled by
  `Inferred` edges"), also clashing with INV-063; INV-063 ("LSP semantic ... trusted repos only");
  SPEC INV-182 and DL-40 ("no defaults, consumers REGISTER servers, never a guessed binary") versus
  DL-345's "DETECTS"; **DL-337 item 5 ("unlisted resolve statically")** — not named as superseded by
  DL-345, which HYLLA's precedence rule requires; DL-40 ("untrusted ingest stays static-only
  PERMANENTLY"), DL-40b, DL-40c, DEFERRED RM23; HYLLA `:383` ("Non-LSP ingest remains static") and the
  §10 hylla-ingest row; MVP_EXECUTION_PLAN `:208-216` ("Track Xf COMPLETE", static only); cascade 52
  LI-v2 ("non-LSP ingest stays static"), LI-SURF-ACTIVATE (option A "undeclared means static; LSP is
  opt-in", still unruled), LI-CORE-STATIC; cascade 24 LI-B5 (absent server REPORTED, ingest continues).
- **(b):** SPEC INV-061 ("No Hylla crate branches on a specific language") is in tension with
  per-language levels unless they arrive by declaration or through bage.
- **(c):** nothing required relative ids before DL-345; DL-301's "absolute only WITHIN a project"
  reads as licensing absolute paths.
- **(d):** DL-328 and HYLLA `:317-319` (enrichment mode: code embeds its own CONTENT) cover containers
  too, not named as superseded by DL-345; SPEC INV-111, `:297`, cascade 50 CE-v2; DL-319/320 `_N`
  splitting applied to containers chunks raw content.
- **(e):** SPEC INV-111, HYLLA `:311-319`, DL-319/320/328 set embedding by mode and content, never by
  declared node kind.

## Confusing

The LSP requirement is split across DL-250, DL-337 item 5 and DL-345, never reconciled, with two
LI-SURF-ACTIVATE forks open. "Level" has two meanings (dependency depth in INV-090, containment above
the file in DL-345). HYLLA §1 does not summarize DL-345. "DETECTS" is undecided against
HARDCODES-NOTHING. SPEC cites stale `gdd.rs` lines and dead section numbers. Code docstrings claim
"repo-relative path" where it is not (`builder/code.rs:1480-1481`, `:1943-1946`).
`hylla-enrich/src/policy.rs:150,175` name `code.Package`, which is never minted. Cascade 24's closure
("risks redoing shipped work") misled: no ingest LSP code ever shipped.

## Missed work

- LSP ingest: cascade 24 failed/closed with zero builders (bage prerequisites shipped); cascade 52
  all pending, predates DL-345. No LSP code in `crates/`.
- Package/module/directory nodes: cascade 37 PG-B2 and PG-B6a complete as prompt bodies and taxonomy
  only; no record owns MINTING nodes above the file. DL-298 canonicalization also unbuilt
  (`builder/code.rs:700`).
- Relative ids: known since cascade 01 T0-D2-e3 (2026-08-09) as a carried unknown, never owned;
  cascade 53 covers UUIDs only.
- Summary-only container embedding and declared eligibility: no record owns them; cascade 50 CE-v2
  plans raw-content embedding for containers.

## Doc edits needed

HYLLA §1 bullet for DL-345 and rewrite `:383`; §10 rows for hylla-ingest, hylla-enrich and
hylla-model; a new dated DL entry naming what it supersedes (DL-337 item 5, DL-328 for containers,
DL-40's "PERMANENTLY" and DL-40b/40c, INV-182's registration-only rule) and ruling LI-SURF-ACTIVATE's
forks; SPEC INV-183, INV-063, the two-ids invariant, a container-levels invariant, INV-111, INV-090;
MVP_EXECUTION_PLAN Track Xf relabelled and the four unowned items added; DEFERRED RM23; HANDOFF
§0-START; the false "repo-relative" docstrings and the cascade 52 contracts.
