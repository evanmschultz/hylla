# Corpus size investigation — why a code-and-docs corpus costs gigabytes (2026-09-17)

Read-only investigation, landed verbatim from the subagent report. Estimates are labelled as such;
the two index figures (320,880 and 37,472 bytes per vector) are MEASURED, the rest are derived.

## Answer

Granularity is the main problem, but not the only one. Every node that carries text is eligible
for embedding, including statement-level nodes: `let`, `use`, attributes, fields, enum variants,
patterns, struct literals and tier-2 sites. It happens because bage's outline admits node kinds by
substring match and recurses through every depth. As a result, 81% of embedded vectors are under
200 characters. The whole-file and module units were REJECTED for being too large.

A second problem: the non-vector side alone is probably several hundred MB. Nested content is
duplicated, FTS5 keeps its own copy of the content, and node ids contain the absolute path. Getting
under 100 MB needs both a coarser granularity and fixes on the storage side.

## 1. What is eligible today

- The only rule is `crates/hylla-model/src/node.rs:490-506` `NodeCore::embedding_eligibility`. It
  excludes `registry.SlotAnchor`, empty or whitespace-only `content`, and nodes with neither content
  nor a locator. There is no kind filter. `embedding.rs:1019` (`plan_content_embeddings`) and
  `embedding.rs:1069` (`eligible_content_count`) both delegate to it.
- Kinds come from `builder/code.rs:690-710` `decl_node`, which mints `code.{block.kind}` for every
  bage outline block; `content` is the exact source slice of that block.
- bage v0.8.7 `src/inspect.rs`: `walk_decls` "always recurses (even into a matched node)"
  (`:136-143`). `is_decl_kind` (`:180-188`) rejects only kinds containing `parameter` or ending
  `_list`/`_type`, and accepts anything ending `_item` or containing any of `DECL_KIND_SUBSTRINGS`
  (`:159-172`: declaration, definition, function, method, class, struct, interface, impl, enum,
  trait, module, namespace). So `let_declaration`, `use_declaration`, `field_declaration`,
  `attribute_item`, `struct_expression`, `tuple_struct_pattern`, `trait_bounds`, `enum_variant`, and
  TS `arrow_function`, `class_body`, `interface_body` are all in. Data formats (`:241-250`) emit every
  JSON `pair` and YAML `block_mapping_pair` at every depth, and every TOML `table`. Hylla already
  notes this: `code.rs:873-874` says bage's matcher "over-emits non-decl kinds".
- Parameters are excluded; statements, imports, fields, attributes and patterns are included.
- Tier-2 sites (`code.Panic`, `Allocation`, `EarlyReturn`, `Spawn`, `code.rs:734-765`) are embedded,
  although `hylla-enrich/src/policy.rs:77` `AnalysisSubstrate` marks them "never summarized".
  UNVERIFIED possible defect: under DL-328 FULL mode these never-summarized nodes may conflict with
  the missing-summary hard-fail.
- Docs: `doc.File` carries no content or locator, so it is ineligible (`builder/doc.rs:315-318`).
  `doc.Section` is locator-only and eligible (`doc.rs:355-358`); sections nest, so an H1 embeds the
  whole document (`doc.rs:14-15`). `doc.Chunk` (`builder/chunk.rs:66`, `target_max_chars: 1000`)
  applies to paged documents. `code.File` carries the whole file as `content` (`code.rs:640-666`).

## 2. Measured on the probe database (crates/hylla-log, 58,571 source bytes)

581 nodes, of which 374 are `registry.SlotAnchor` (1.8 anchors per real node). 202 embeddings.

Embedded by kind: let_declaration 58, function_item 35, attribute_item 24, const_item 16, Panic 10,
use_declaration 8, field_declaration 8, enum_variant 7, struct_expression 5, code.table 4,
struct_item 4, tuple_struct_pattern 3, trait_bounds 3, impl_item 3, enum_item 3, Allocation 3,
static_item 2, generic_function 2, plus one each of struct_pattern, Spawn, EarlyReturn, File.

Not embedded: 3 ImportTarget (no content); `code.File` lib.rs, 57,817 chars, rejected over cap;
`code.mod_item`, 45,371 chars (the test module), rejected over cap.

Embedded content size (chars): under 40: 57 (28%); 40-99: 59 (29%); 100-199: 48 (24%); 200-499: 13
(6%); 500-1,999: 19 (9%); 2,000-7,999: 6 (3%). 57% under 100, 81% under 200. Average by kind:
attribute_item 13, field_declaration 19, enum_variant 23, tuple_struct_pattern 8, EarlyReturn 6,
use_declaration 41, let_declaration 132, function_item 1,096.

Bytes by table (dbstat), 68,255,744 total: vec index shadow 64,819,200 (320,887 per vector);
node_embeddings 1,658,880 (8,212 per row); everything else 1,724,416 — nodes 405,504,
nodes_fts_content 282,624 (a second full copy of content), nodes_fts_data 98,304, node indexes about
364,000, edges plus indexes about 230,000 (205 edges).

Duplication: content stored across nodes totals 157,248 chars, 2.7x the source, because nested nodes
each carry their parent's slice. Average `node_id` is 157 chars because it embeds the absolute path;
`file_path` is absolute too (UNVERIFIED whether from the probe invocation or the walker).

Index formula (inferred): 37,472 per vector ~ own f32 vector (6,144) + 20 x float8 neighbours
(1,536 each) + ~30 B per neighbour; 320,880 fits about 51 float32 neighbours at d=1536.

## 3. Whole-repo extrapolation (ESTIMATES)

1,191 files ingested (gitignore respected): .rs 426 (12.08 MB), .md 60 (2.56 MB, 1,209 headings),
.ts 337 (1.91 MB), .tsx 162 (1.19 MB), .json 43, .toml 35; about 18.1 MB of text. Eligible nodes
today ~87-95k (Rust ~64k, TS/TSX ~17-20k, other ~5k), consistent with the ~100k observed.

At N=100k: raw f32 vectors 614 MB at 1536 dims, 205 MB at 512; index 3.75 GB at 37,472 B/vector,
32.1 GB at the current default.

## 4. Best practice (primary sources)

- cAST, https://arxiv.org/abs/2506.15655: "recursively breaks large AST nodes into smaller chunks and
  merges sibling nodes while respecting size limits"; caps at 2,000 non-whitespace chars; +4.3
  Recall@5 on RepoEval; split-only chunking produced excessive small chunks and hurt retrieval.
- LlamaIndex CodeSplitter: 40 lines, 15 overlap, 1,500 max chars.
- Continue: one chunk per class or function, nested bodies collapsed, under a token cap.
- Greptile, https://www.greptile.com/blog/semantic-codebase-search: chunk "on a per-function level";
  "works better if you first translate the code to natural language" (supports DL-328).
- Cursor: "splits it into syntactic chunks"; caches embeddings by chunk content.
- Sourcegraph Cody moved to BM25; Aider uses no embeddings (ranked file/symbol map).
- No primary source embeds fields, imports, attributes or single statements as their own vectors.
- Markdown: one node per heading section with its header path; Anthropic contextual retrieval
  chunks "usually no more than a few hundred tokens".
- Dimensions/quantization: OpenAI `dimensions` shortens 3-small; HF reports int8 keeps ~99.3% of
  retrieval quality, binary ~96% with rescoring at 32x less storage; Qdrant scalar quantization error
  "usually less than 1%"; Copilot's Matryoshka model gives a "~8x smaller index".

## 5. Recommendation

Eligible: named callable and type units (fn/method, struct, enum, trait, impl, class, interface,
type alias, module, tests); top-level consts/statics and file headers merged into one chunk per file;
Markdown leaf sections with small neighbours merged up to ~1,500-2,000 chars; small config files as
one unit; units above the cap split into `_N` pieces (DL-319/320, unbuilt today).

Not eligible: let, use, attribute, field, enum_variant, patterns, struct_expression, trait_bounds,
tier-2 sites, deep JSON/YAML pairs, ImportTarget. Their text folds into the parent unit; they stay
graph and FTS nodes only where an edge needs them.

Where the fix lands: bage's `is_decl_kind` substring matcher, upstream per DL-307; or a declared
eligible-kind registry in Hylla (it must be declared, not compiled in, per HYLLA §1).

Expected size for this repo at ~20k eligible units (ESTIMATES): raw vectors 123 MB (1536 f32), 41 MB
(512 f32), ~10 MB (512 int8); index 749 MB at 37,472 B/vector, ~258 MB at 512/float8/20 and ~79 MB at
512/float1bit/20 (formula-derived, UNMEASURED), 0 MB with an exact scan (UNMEASURED latency, likely
tens of ms); non-vector ~350-470 MB today, ~90-150 MB after (a) content only on units with locators
elsewhere, (b) FTS5 external-content, (c) repo-relative ids, (d) no over-emitted nodes or excess
anchors. Under 100 MB total needs ~20k units, 512 dims or float8, no ANN index or a
float1bit/<=16-neighbour one, and fixes (a)-(c).

Caveats: node counts come from calibrated regex line counts, not a parse; index sizes other than the
two measured figures are formula-derived; in FULL mode statement-level nodes would each need an LLM
summary too, which is UNVERIFIED.
