# ta_inspiration_history.md

Archived from SPEC §6.7 by DROP_5.3 build 2026-05-14 per dev decision (§6.7 supersede; existing ta-patterns content was research-stage notes about a pattern current Hylla already implements via tree-sitter AST). Replaced in SPEC by refined-hybrid (c') dep-tracking model. Preserved here for audit trail.

---

## Archived SPEC §6.7 content (verbatim)

### 6.7 Patterns from ta worth evaluating (inspiration, not integration)

Per `RESEARCH_TA_MARKDOWN.md` (verified):

- **§6.7.1 Hand-rolled scanners as a first-class polyglot tool, not just tree-sitter.** ta's `internal/backend/md/scanner.go` walks bytes with a stack-machine over ATX heading levels — no tree-sitter. Rationale: tree-sitter-markdown's CommonMark tokenizer is heavier than needed when structural slicing is heading-only. The rebuild's polyglot adapter interface (§6.1) accepts EITHER a tree-sitter parse OR a hand-rolled scanner output — backend authors pick per-language.
- **§6.7.2 Single small `Backend` interface as the format-agnostic seam.** ta defines `record.Backend` with 4 methods (`List` / `Find` / `Emit` / `Splice`) at `record.go:63-82` — both md and file-record backends compile-time-assert it. The rebuild's `lang.Adapter` (§6.1) takes the same shape: small interface, multiple implementations, compile-time assertion.
- **§6.7.3 Hierarchical `<type>.<chain>` addressing for record identity.** ta's `Section.Path()` walks parent → child slugs. The rebuild's structural-node IDs adopt the same hierarchical slug pattern for navigable, human-readable identifiers.
- **§6.7.4 Universal `items[]` shape on every data tool.** ta's MCP tools take `items[]` where length 1 = single, length >1 = batch (`tools.go:22, 67, 92, 117, 140`). Collapses N similar tools into one shape. The rebuild's MCP read + mutation tools adopt the same `items[]` shape — agents see fewer distinct tool schemas; batch + single share the same call shape.
- **§6.7.5 Per-call schema-validation gates on mutations.** ta's `Registry.Validate(sectionPath, data) *ValidationError` runs BEFORE mutation writes. The rebuild's `graph_edit.*` tools adopt the same per-call validation gate via `core.Schema.Validate` returning a typed error.
- **§6.7.6 Sharply-separated read vs mutation tool surface.** ta's 9 tools split clean: `get` / `list_sections` / `search` / `schema` (read) vs `create` / `update` / `delete` / `move` / `init` (mutation). The rebuild keeps the same separation — read tools never have mutation side effects; mutation tools never advertise as read.

Each pattern is an INPUT to the design conversation per rebuild drop. Some may be adopted, some rejected. ta does not constrain the rebuild — it informs it.
