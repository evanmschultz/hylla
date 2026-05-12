# Plan QA Falsification — DROP_1.5 (service/node) — Round 1

**Reviewer:** plan-qa-falsification subagent (round 1)
**Target plan:** `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.5_SERVICE_NODE/PLAN.md` (revision in tree at session start)
**Verdict:** `fail` — 2 CONFIRMED counterexamples (one critical-spec drift, one YAGNI), plus tightening recommendations
**Adversarial goal:** construct concrete counterexamples that break the plan's claims; record REFUTED / CONFIRMED / EXHAUSTED per attack family.

---

## 1. Verdict summary

- `fail` — two CONFIRMED counterexamples land:
  - **§2.1 (CONFIRMED, critical)**: `Request` struct field-set is internally inconsistent with the proposed function signatures *and* with the upstream `handleNodeFull` arg-binding path. As written it is dead-on-arrival.
  - **§2.2 (CONFIRMED, medium)**: `Request` is added as an exported symbol with zero call-site consumers in this sub-drop and zero AC line testing it — speculative YAGNI surface.
- Five attacks were REFUTED with evidence (§3.1–§3.5).
- Three EXHAUSTED-no-counterexample tightening recommendations (§4.1–§4.3).
- Hylla feedback in §5.

---

## 2. Counterexamples (CONFIRMED)

### 2.1 (CONFIRMED, critical) — `Request` struct field-set is mis-spec'd against the call site

**Premises (what the plan claims):**

- PLAN.md lines 85-87 and 185 declare a typed service-layer struct:

  ```go
  type Request struct {
      ArtifactRef core.ArtifactRef
      SourceID    string
      Snapshot    int64
      TraversalScope string
      NodeID      string
      Limit       int
      DetailMode  string
  }
  ```

- PLAN.md line 71 motivates the shape from "the fields `handleNodeFull` actually passes to service functions (`ArtifactRef`, `Branch`, `GraphRef`, `NodeID`, `DetailMode`, `TraversalScope`, `Limit`, `Snapshot`)."

**Evidence (what the code actually shows):**

- `internal/cli/mcp_types.go` lines 133-143 (`nodeFullArgs`) — the actual MCP wire-deserialization shape — declares: `GraphRef`, `ArtifactRef`, `Branch`, `NodeID`, `DetailMode`, `TraversalScope`, `Limit`, `Snapshot`. No `SourceID`.
- `internal/cli/mcp_tools.go` lines 1340-1408 (`mcpServer.handleNodeFull`) — the only production caller — does the following with these fields:
  1. `parseScopedRepoRef(args.ArtifactRef, args.Branch)` → produces a `core.ArtifactRef` (lines 1360-1363). `Branch` is *folded into* `ArtifactRef`, never passed as a separate value to anything below.
  2. `s.registry.selectGraph(args.GraphRef)` (line 1356) — `GraphRef` is consumed by registry lookup; never passed to query / redact / normalize.
  3. `s.resolveScopedRepoRef(ctx, graph, repoRef)` (line 1364) — re-resolves the canonical `repoRef`.
  4. `graph.loadRepoMetadata(ctx, repoRef)` (line 1372) — fetches `metadata`.
  5. `metadata.SourceID` (line 1388) — `SourceID` is produced from metadata lookup, **not from the args**.
  6. `traversal.nodeFullPayload(ctx, nodeID, limit)` (line 1393) — calls into 1.4's nav scope; not in 1.5's scope.
  7. `redactNodeFullResponse(raw, metadata)` (line 1399) — the only service/node entry point for redaction.

**Trace (the discrepancies):**

- `SourceID` IS in the proposed `Request` struct, but `SourceID` is NEVER on the MCP wire. It is derived inside `handleNodeFull` from `metadata.SourceID`. So Phase 2's rewire would have to populate `Request.SourceID = metadata.SourceID` *after* calling `loadRepoMetadata` — meaning `Request` cannot be a "deserialize-once-call-three-functions" carrier; it can only be assembled post-metadata. The plan's framing "typed service-layer input" obscures that.
- `GraphRef` and `Branch` ARE on the wire and IN the plan's prose narrative (line 71) but are NOT in the `Request` struct (line 86). The plan's own motivation list contradicts its own struct definition.
- Three exported functions (`BuildNodeFullQuery`, `RedactResponse`, `NormalizeDetailMode`) all take positional arguments — none of them takes a `*Request`. The struct has no consumer in this sub-drop's API surface (see §2.2 for the YAGNI angle).
- AC line 42-46 enumerates exported symbols including `Request`, but no AC line specifies what `Request` is used for or which test exercises it.

**Conclusion (counterexample):**

A builder following this plan would correctly add the `Request` symbol because it's in `KindPayload.changes` (line 84-87), but the struct shape (a) omits `Branch` and `GraphRef` which the plan's own prose says belong, (b) includes `SourceID` which is not a wire field but a derived value, and (c) is consumed by zero functions in the same package. Phase 2's eventual wire-up of `handleNodeFull` would either rewrite the struct or bypass it. Either way, this sub-drop ships a wrong/dead type.

**Fix recommendation (orchestrator-routed):**

Two clean options for the planner brief — pick one explicitly, do not leave the struct under-spec'd:

1. **Drop `Request` entirely** (preferred for YAGNI). The three functions stay positional. Phase 2 (sub-drop 1.8 / 1.10) decides on a Request struct at the point of rewire when the carrier's shape is determined by then-known call sites.
2. **Keep `Request`** but (a) align fields with `nodeFullArgs` exactly (`GraphRef`, `ArtifactRef`, `Branch`, `NodeID`, `DetailMode`, `TraversalScope`, `Limit`, `Snapshot`), (b) drop `SourceID` (it is metadata-derived, not request-derived), (c) document that it's the MCP-layer-input shape used at Phase 2 by the rewired `handleNodeFull` to pass-through to service helpers, and (d) add at least one AC line ("`Request` round-trips through `json.Marshal`/`Unmarshal` for `nodeFullArgs` test inputs") so the symbol has a falsifiable acceptance bar.

Recommendation: option 1 — defer the typed carrier to Phase 2 when the rewire's exact shape is decidable.

---

### 2.2 (CONFIRMED, medium) — `Request` is YAGNI: exported symbol, zero consumers, zero tests in this sub-drop

**Premises:**

- PLAN.md AC line 42 names `Request` as an exported symbol.
- PLAN.md KindPayload (lines 84-87) adds `Request`.
- PLAN.md Droplet 1.5.1 description (line 185) declares `Request` is "typed service-layer input."

**Evidence:**

- AC lines 42-46 do not include any acceptance bar that exercises `Request`.
- ValidationPlan lines 49-54 do not mention `Request`.
- Test enumeration in KindPayload (lines 130-153) and Droplet 1.5.1 description (lines 192-198) names four test funcs: `TestBuildNodeFullQuery_IncludesDefinesValueOf`, `TestBuildNodeFullQuery_SourceTraversalScope`, `TestNormalizeDetailMode`, `TestRedactResponse`. None test `Request`.
- The three exported functions in this sub-drop's API (`BuildNodeFullQuery`, `RedactResponse`, `NormalizeDetailMode`) all take positional args; none takes a `Request`.

**Trace:**

- Plan says "callers should not hard-code string values" (line 72) as the rationale for exporting `DetailModeNormal` / `DetailModeRaw` constants. There is no equivalent rationale paragraph for `Request`.
- Plan line 61 says "`service/node.Request` is the typed service-layer shape (scoped to what the service function actually needs)" — but there is no service function in this sub-drop that takes it.
- The first concrete `Request` consumer would land in Phase 2 (sub-drop 1.8 / 1.10) when `handleNodeFull` is rewired. That is the right time to introduce the struct — when the rewire shape is known.

**Conclusion:**

Adding `Request` now is **speculative scaffolding** — an exported public API element with no current consumer, no current test, and no current acceptance bar. Hylla CLAUDE.md § "Smallest concrete design" explicitly prohibits "abstraction for hypothetical future variation." This trips that wire.

**Fix recommendation:**

Drop `Request` from this sub-drop's `KindPayload`, AC, and Droplet 1.5.1 enumeration. Introduce it in Phase 2 when `handleNodeFull` rewire defines the consumer. This is a smaller cut — sub-drop 1.5 ships exactly what the existing CLI code already proves it needs.

If the planner believes Phase 2 will be made significantly cleaner by a pre-committed type now, the next round should add (a) an explicit AC line that tests the struct (e.g. round-trip a known `nodeFullArgs` JSON through marshal/unmarshal to `Request`), and (b) align the field-set with `nodeFullArgs` per §2.1.

---

## 3. Attacks REFUTED (with evidence)

### 3.1 (REFUTED) — Cross-sub-drop dep: does `service/node` need `service/nav`?

**Premise:** A latent compile-time or runtime import from `service/node` to `service/nav` (sub-drop 1.4 scope) would force a `blocked_by` ordering not declared in the plan.

**Evidence:**

- `handleNodeFull` at `mcp_tools.go:1340-1408` orchestrates: `service/nav.nodeFullPayload(ctx, nodeID, limit)` for raw bytes (line 1393), then `service/node.redactNodeFullResponse(raw, metadata)` (line 1399). Each is a separate call from the CLI handler.
- `redactNodeFullResponse` body (lines 1411-1447) takes `raw []byte, metadata core.ArtifactMetadata`. It imports only `encoding/json`, `fmt`, and `core` types (`EmbeddingModeSummaryContentDocstring`, `EmbeddingModeContentDocstring`). No nav-package symbols.
- `buildNodeFullQuery` (`mcp_queries.go:662-684`) imports `rootNodeFilter`, `traversalFilter`, `repoRefValue` — all `service/scope` (sub-drop 1.0, done). No nav dep.
- `normalizeNodeFullDetailMode` (`mcp_queries.go:192-199`) is pure stdlib.
- `nodeFullPayload`, `loadNodeFullRootPayload`, `nodeFullRootNode` — all currently in `mcp_logical_traversal.go` per sub-drop 1.4's PLAN.md. They are owned by 1.4 and the caller orchestration sits at `handleNodeFull` (in CLI), not inside `service/node`.

**Conclusion:** REFUTED. Plan correctly notes (lines 60-61, 222-237) that `service/node` does not import `service/nav` and that Phase 2 (sub-drop 1.8 / 1.10) handles the call-site orchestration. The `nodeFullPayload` boundary is at the CLI handler, not inside the service-layer package.

### 3.2 (REFUTED) — L2 walk completeness: any redaction helper missed?

**Premise:** A private helper in the `redactNodeFullResponse → annotateEmbeddingField → embeddingDimensions` chain is missing from the plan's enumeration.

**Evidence (Hylla `hylla_search_keyword` + direct read of `mcp_tools.go:1411-1484`):**

- `redactNodeFullResponse` (lines 1411-1447): calls `annotateEmbeddingField` (3x at lines 1438-1440), uses `core.EmbeddingModeSummaryContentDocstring` (lines 1438-1440), `core.EmbeddingModeContentDocstring` (lines 1439-1440), `metadata.SummaryAvailable` (line 1433), `metadata.EmbeddingMode` (lines 1438-1440), stdlib `encoding/json`, `fmt`.
- `annotateEmbeddingField` (lines 1450-1470): calls `embeddingDimensions` once (line 1462); uses stdlib only.
- `embeddingDimensions` (lines 1473-1484): pure type-switch on `[]any`/`[]float32`/`[]float64`. No external calls.

**Conclusion:** REFUTED. The three-symbol chain (`redactNodeFullResponse`, `annotateEmbeddingField`, `embeddingDimensions`) is complete. Plan correctly enumerates all three in KindPayload (lines 113-128) and Droplet 1.5.1 description (points 5-7, lines 188-190).

### 3.3 (REFUTED) — `buildNodeFullQuery` L2 walk: missed scope dep?

**Premise:** `buildNodeFullQuery` imports a helper not enumerated in the plan.

**Evidence:** `mcp_queries.go:662-684` body shows three calls — `rootNodeFilter(repoRef, snapshot)`, `traversalFilter(scope, repoRef, sourceID, snapshot)` (used 4x for the four reverse-edge filters at lines 668-671), `repoRefValue(repoRef)`. All three are in `service/scope` (sub-drop 1.0, done). Plus stdlib `fmt`, and a `max(limit*4, 25)` literal (Go 1.26 builtin). No other deps.

**Conclusion:** REFUTED. Plan correctly maps to `scope.RootNodeFilter`, `scope.TraversalFilter`, `scope.RepoRefValue` (lines 110, 187).

### 3.4 (REFUTED) — `normalizeNodeFullDetailMode` L2 walk

**Premise:** Missing dep.

**Evidence:** `mcp_queries.go:192-199` body is `strings.TrimSpace` + a switch over the two constants. Stdlib only plus the two constants.

**Conclusion:** REFUTED. Plan correctly enumerates the two constants (lines 91-99) and the function (lines 100-105) with only the constants as deps.

### 3.5 (REFUTED) — Surface-collapse / sizing

**Premise:** Single droplet at ~80-100 LOC is suspicious (either too small to be a droplet, or hiding more work).

**Evidence:**

- AGENT_CASCADE_DESIGN.md / CLAUDE.md atomic-droplet sizing rule: ~80 LOC typical, ~200 LOC soft ceiling, ≤3 files. This droplet: 1 production file, 1 test file, ~80-100 LOC est. Squarely within atomic range.
- No production callers for `buildNodeFullQuery` in current snapshot (PLAN.md line 58, RiskNote); only test callers. Symbol is self-contained.
- The four other symbols (`normalizeNodeFullDetailMode`, `redactNodeFullResponse`, `annotateEmbeddingField`, `embeddingDimensions`) plus two constants form one cohesive domain. Splitting into two droplets would create artificial same-package serialization.

**Conclusion:** REFUTED. Single droplet is correct for this surface area. The "could it merge with something else?" alternative is bounded by package boundary — `service/node` is genuinely distinct from `service/nav`, `service/refs`, `service/scope`, `service/normalize` in domain (response redaction + node-full query). No merge target exists.

---

## 4. Tightening recommendations (EXHAUSTED-no-counterexample)

### 4.1 — AC line tightening: `file:line` anchors

AC bullets at lines 42-48 mention symbol names but no `file:line` anchors. ContextBlocks references at lines 68-70 do give `internal/cli/mcp_queries.go:33-34, :662, :192-199` and `mcp_tools.go` for redaction. Once-removed, the builder must cross-reference between AC and ContextBlocks. Recommendation: inline `file:line` anchors into AC bullets so the builder reads one consolidated spec.

Concrete refs the builder needs (verified this round):

- `nodeFullDetailModeNormal`, `nodeFullDetailModeRaw`: `internal/cli/mcp_queries.go:33-34`
- `normalizeNodeFullDetailMode`: `internal/cli/mcp_queries.go:191-199`
- `buildNodeFullQuery`: `internal/cli/mcp_queries.go:661-684`
- `redactNodeFullResponse`: `internal/cli/mcp_tools.go:1411-1447`
- `annotateEmbeddingField`: `internal/cli/mcp_tools.go:1449-1470`
- `embeddingDimensions`: `internal/cli/mcp_tools.go:1472-1484`
- `nodeFullArgs`: `internal/cli/mcp_types.go:133-143`

### 4.2 — Mage target syntax

AC line 46 reads `mage checkPkg internal/service/node`. Per `workflow/drops/DROP_1_MCP_SERVICE_LAYER/DROP_1.0_SERVICE_FOUNDATION` Phase 1b builder discovery, mage targets require the `./` prefix on package paths (sub-drop 1.3 PLAN.md N.6 documents this explicitly). Recommendation: change to `mage checkPkg ./internal/service/node` to keep cross-sub-drop consistency.

### 4.3 — Test-name granularity for `TestRedactResponse`

Droplet description line 197 specifies four cases inside one `TestRedactResponse`: empty raw fast-path, summary-unavailable deletion, embedding annotation, malformed JSON error. Reasonable, but the AC line should specify table-driven (Go convention `t.Run(name, func(...){...})`) so each case is named in the failure output. Recommendation: rename the case bullets in the description to `t.Run` names: `EmptyRawPassthrough`, `SummaryUnavailable_DeletesFields`, `EmbeddingMode_SummaryContentDocstring_AnnotatesAll`, `EmbeddingMode_Unknown_HidesEmbeddings`, `MalformedJSON_ReturnsError`. Same for `TestNormalizeDetailMode` cases at line 196.

---

## 5. Hylla Feedback

- **`hylla_node_full(detail_mode=raw)` blew the 25,000-token result cap for all four queried node IDs** (`redactNodeFullResponse`, `mcpServer.handleNodeFull`, `buildNodeFullQuery`, `normalizeNodeFullDetailMode`). Each response was 120-147 KB, dumped to spillover-file paths the agent must then sequentially re-read. Token bombs like this make Hylla unusable for routine planner-level walks — the fallback is to `Read` the source file directly (which is faster and cheaper). **Rebuild MCP ask:** `detail_mode=raw` should either chunk by default at a sub-cap size (e.g. 20K tokens) or be replaced by a `detail_mode=body_only` mode that returns just `content` + `docstring` + immediate `code.depends_on` list, dropping the dependency-relations / external-docs / commit-membership / scc blobs that dominate the payload. Same root cause as sub-drop 1.3 N.7 Hylla Feedback; persistent friction.
- **`hylla_search_keyword(id_search_mode=tail_symbol, visibility_mode=include_private)` worked first-try** on all four symbol queries (`redactNodeFullResponse`, `buildNodeFullQuery`, `handleNodeFull`, `normalizeNodeFullDetailMode`) — no fallback needed for symbol discovery. The miss was at expansion, not at search.
- **Bash `grep`/`awk` were sandbox-blocked**, forcing literal `Read` with manual offset/limit to verify the exact line ranges in `mcp_tools.go` (1838 lines) and `mcp_queries.go` (698 lines). Two ergonomic asks: (1) Hylla `hylla_node_full(detail_mode=concise)` returning `file_path` + `start_line` + `end_line` + immediate-callees would replace the grep pattern entirely; (2) `Glob` cannot do content-search, so the sandbox prevented a routine "where is this symbol declared in this file" pattern. The fallback (binary-search via `Read` with offset) cost ~5 extra round-trips for what should have been one `grep -n`.

No fallback used for Go semantic queries this round at the symbol-discovery layer — Hylla resolved all four seeds. Friction is at the expansion + line-anchor steps.
