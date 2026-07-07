# Båge Update — How Hylla Consumes Båge v0.4.0 (shipped)

> **Purpose.** The companion design docs (`BAGE_INTEGRATION_PLAN_ADJUSTMENT.md`,
> `BAGE_NODE_GRANULARITY_AND_LSP_ABSENCE.md`) describe *what* the integration is and *why*.
> This file is the *operational* update: Båge **v0.4.0 has shipped** as a public Go library.
> Release line: v0.1.0 (first) → v0.2.0 (file-lifecycle ops, §5) → v0.2.1 (LSP rename
> readiness fix) → v0.3.0 (structured read + serialization + public error taxonomy, §6) →
> v0.4.0 (`--format text|json|toon` on *every* verb + the error envelope on edit verbs).
> Below: the import path, the exact exported surface Hylla links, and migration steps. Authored
> 2026-06-02, updated 2026-06-14. Status: READY — `github.com/hylla-io/bage@v0.4.0` is `go get`-able.

---

## 0. What shipped

- **Repo:** `github.com/hylla-io/bage` — **PUBLIC**, tagged **`v0.4.0`** (latest; line: v0.1.0 → v0.2.0 → v0.2.1 → v0.3.0 → v0.4.0).
- **Library:** `pkg/bage` (the package Hylla links). **CLI:** `cmd/bage` (standalone; Hylla
  does not import it).
- **Engine:** official `github.com/tree-sitter/go-tree-sitter` CGO bindings (ADR-0002),
  20 grammars + a lossless grammar-free text fallback. CGO is required to build (the §3.1
  CGO decision applies — Hylla's binary inherits CGO via this link; cross-compile with
  `zig cc`).
- **Gates green at tag:** `mage ci` (race + vet + fmt + tidy + build, ~80% cov),
  `mage lsp` (10-language container-verified rename), `mage fuzz` (normalize idempotency +
  text-fallback losslessness).

```sh
go get github.com/hylla-io/bage@v0.4.0
```

**Proxy caveat (transient):** `proxy.golang.org` may briefly serve a stale negative cache
from the repo's private era. If `go get` 404s right after switching, use
`GOPROXY=direct GOSUMDB=off go get github.com/hylla-io/bage@v0.4.0` once, or retry shortly.

---

## 1. The exported surface Hylla links against

All from `package bage` (`github.com/hylla-io/bage/pkg/bage`). Behavior on `*Editor`; data
types are re-exported aliases of the internal packages, so Hylla passes its own values in
without importing `internal/*`.

### 1.1 The hash single-source (load-bearing for cross-system identity)

This is the seam SPEC §6.7.5 / §2 of the integration doc turns on. Hylla **deletes its own
copy** of these and calls Båge's, so `region_hash` / `raw_hash` / `norm_hash` are
**bit-identical by construction**, not by convention:

```go
func bage.Normalize(b []byte) []byte                       // LF + trailing-ws + BOM-last normalization
func bage.RawHash(h bage.Hasher, raw []byte) string        // xxHash %016x of raw bytes (offset gate)
func bage.NormHash(h bage.Hasher, raw []byte) string       // xxHash %016x of normalized bytes (drift classifier)
func bage.RegionHash(src []byte, start, end int) string    // xxHash %016x of NORMALIZED region bytes
```

- `RawHash` / `NormHash` take a `Hasher` → pass `bage.XXHasher{}` (`cespare/xxhash/v2`,
  already a Hylla dep). `RegionHash` / `Normalize` are hasher-less.
- **Normalization rule (must stay byte-identical):** drop all `\r` → strip trailing
  horizontal whitespace per line → **strip ALL leading BOMs LAST** (the idempotency fixpoint:
  a `\r`-split BOM `EF BB \r BF` reconstitutes a BOM once CRs are removed, so BOM-strip runs
  after CR removal). A fuzz-found bug; do not reorder.

### 1.2 Edit engine (the file leg of the dual-write coordinator, §1/§8a)

```go
func bage.Open(cfg bage.Config) (*bage.Editor, error)      // Lang optional → per-file auto-detect
type  bage.Config struct { Lang; Hasher; Formatter; Linter; WALDir string; LSPCommand []string }

func (*Editor) Prepare(ctx, edits []Edit, anchors []FileAnchor) (*Plan, error)
func (*Editor) Commit(plan *Plan) ([]EditResult, error)
func (*Editor) Rollback(plan *Plan) error
func (*Editor) Apply(ctx, edits []Edit, anchors []FileAnchor) ([]EditResult, error)  // Prepare+Commit
func (*Editor) Rename(ctx, file string, line, col uint32, newName string) (*Plan, error)  // LSP WorkspaceEdit
func (*Editor) Recover(ctx) error                          // replay WAL after crash
func (*Editor) Parser() bage.ParserPort
func (*Editor) Close() error
```

`WALDir` + `Recover` are the §1 WAL-as-file + crash-replay contract. `Apply` is the
convenience Prepare+Commit; the coordinator that needs the graph leg staged between the two
uses `Prepare`/`Commit` explicitly.

### 1.3 Data types (aliases — pass your own values, no `internal` import)

```go
type bage.Region     = // {Path, StartByte, EndByte, StartLine, EndLine, StartCol, EndCol, RegionHash}
type bage.FileAnchor = // {Path, RawHash, NormHash}
type bage.Edit       = // {Region, NewText}
type bage.EditResult = // {Path, ChangedStart, ChangedEnd, NewRegionHash, NewFileRawHash, NewFileNormHash, NewStartLine, NewEndLine}
type bage.Plan; bage.Tree; bage.Node; bage.ParserPort; bage.Hasher; bage.XXHasher; bage.ConflictError
type bage.Formatter; bage.Linter; bage.CmdFormatter; bage.CmdLinter
```

- `Region.StartByte == bage.LineSentinel` (`-1`) marks a line-addressed region (resolve from
  `StartLine`/`EndLine`). `RegionHash == ""` ⇒ no anchor, byte range treated authoritative
  (single-model file mode) — the coordinator should always supply a hash.
- `EditResult` **is** the §8 write contract — feed it straight into incremental re-ingest
  (`Tree.Edit` + `ChangedRanges`). Re-ingest is **structural only** (§8b): do NOT auto-fire
  enrichment.

### 1.4 Parser + inspection (the §3 ParserPort Hylla consumes)

```go
func bage.NewParser() bage.ParserPort                      // shared tree-sitter engine
func bage.LangForPath(path string) bage.Lang               // ext/basename → Lang, never Unknown (falls to LangText)
func bage.OpenFile(ctx, path string) (*bage.OpenedFile, error)  // auto-detect + parse, read-only
func bage.Outline(tree *bage.Tree) []bage.Symbol           // declarations w/ byte + line ranges
// 21 Lang consts: LangGo … LangMarkdown, LangText (grammar-free lossless fallback)
```

Hylla consumes **this** `ParserPort` for byte-addressable ingest instead of owning a second
tree-sitter parser (§3). `LangText` (`Native == nil`) is the lossless line-granular fallback
for grammar-less types — non-byte-addressable formats (epub/docx/pdf/ipynb) stay on Hylla's
read-only doc adapters with `Position == nil` (§6).

---

## 2. Migration steps (polyglot-foundation rebuild)

1. **Add the dep:** `go get github.com/hylla-io/bage@v0.4.0`; commit to a parked drop's
   `go.mod`/`go.sum`.
2. **Delete Hylla's hash + normalize copy**; re-point every `region_hash`/`raw_hash`/
   `norm_hash` call site at `bage.RegionHash`/`bage.RawHash`/`bage.NormHash`/`bage.Normalize`
   (`bage.XXHasher{}`). **This is a behavioral no-op** — Hylla's normalizer was already made
   bit-identical to Båge's, so digests do not change; drop_050-final is the switch.
3. **Re-point the parser:** ingest of byte-addressable formats uses `bage.NewParser()` /
   `bage.OpenFile` / `bage.Outline` behind the `ParserPort`; retire any parallel goldmark/
   second-tree-sitter path (§6). `StructuralMapper` / `RefResolver` / node-granularity stay
   Hylla's.
4. **Wire the coordinator's file leg** to `Open`/`Prepare`/`Commit`/`Rollback` with a
   `WALDir`; resolve `node_id → {Region, FileAnchor}` **under Båge's per-file lock, per edit,
   immediately before applying** (§8a), then incrementally re-ingest each `EditResult`
   (structural-only, §8b).
5. **Rename** routes through `Editor.Rename` (LSP `WorkspaceEdit`) → versioned bulk
   transition (§5): re-identify the declaration node, content-version the referencers, in one
   commit.
6. **CGO build:** the §3.1 decision lands — amend §1.1.12 to permit CGO (static binary, no
   runtime shared-lib dep), cross-compile via `zig cc`.

---

## 3. Drop mapping (consumers of this surface)

The parked drops 050-final / 040 / 042 / 046 / 047 consume the above. drop_050-final is the
hash single-source switch (no-op by construction). The companion docs remain the *design*
authority; this file is the *current shipped API* they bind to. If a signature here disagrees
with a companion doc, **this file wins** (it reflects the tagged code) — and the disagreement
is a finding to reconcile back into the design doc.

---

## 4. Caveats / open

- **C#/Java LSP rename** is defined but pending hardening (csharp-ls install / jdtls boot
  timeout) — not in the verified 10-language rename set (go/python/ts/tsx/js/jsx/rust/c/cpp/
  swift). Rename for those two errors loudly until hardened; byte-range edits work regardless.
- **Read shipped** (v0.3.0) — obsoletes the old "no read in the CLI" caveat. `Editor.Read` /
  `ReadBlocks` (library) + the `read` CLI verb give a structured, content-anchored read; see §6.
- **Version pinning:** pin `@v0.4.0` (not `@latest`) in Hylla's `go.mod` so a Båge minor bump
  is an explicit Hylla update, not a silent drift. Båge follows semver: feat → MINOR,
  fix → PATCH, pre-1.0 breaking → MINOR.

---

## 5. File-lifecycle ops — SHIPPED in bage v0.2.0

Shipped (bage `ADR-0004` + `SPEC.md` §10), tagged **`v0.2.0`** on `main`. These ops are live
on the `pkg/bage` facade (`Editor.Create/Delete/Move/ApplyBatch` + the `Op` / `DeleteResult` /
`MoveResult` / `BatchResult` types + `ErrExists`/`ErrNotFound`) and as `bage` CLI verbs
(`create`/`delete`/`move`/`show`/`diagnose`). **Bump the pin to `@v0.4.0`** to consume them:
`go get github.com/hylla-io/bage@v0.4.0`.

### 5.1 The `Op` batch (generalizes the edit engine)
The transaction unit becomes `[]Op` — a tagged sum `Edit | Create | Delete | Move` — through the
**same** `Prepare`/`Commit`/`Rollback`/WAL. A heterogeneous batch (e.g. create + edit callers +
delete) is **one logical change** → Hylla maps it to **one graph mutation**. `Apply`/`rename`
stay as the Edit-only / rename-only cases.

### 5.2 Per-op contract (what Hylla supplies → what it gets back → graph action)
- **Create** — Hylla supplies `{path, content}` (+ optional overwrite `raw_hash`); bage anchors on
  **non-existence** (existing path → hard reject, never clobber), returns whole-file
  `raw_hash`/`norm_hash` + per-node **outline** → Hylla **ingests N new nodes**.
- **Delete** — Hylla supplies `{path, expected raw_hash}`; bage hard-rejects on drift, WAL-captures
  bytes, unlinks → Hylla **closes every node version** in that file (time-travel keeps history).
- **Move** — Hylla supplies `{src, dst, expected src raw_hash}`; bage = anchored-delete(src) +
  anchored-create(dst). MVP = relocate only → Hylla **re-identifies the moved file's nodes**
  (path-based ID change = versioned bulk transition, same shape as §5 symbol-rename). Reference/
  import breakage → **diagnostics** (5.4), not silent fixup. Opt-in `--fixup` reuses the
  `rename`→`WorkspaceEdit`→atomic-batch path.
- **Mixed batch** — `[]Op` commits all-or-nothing → **one** Hylla graph mutation spanning new
  nodes + closed versions + re-identifications + content-versioned referencers.

### 5.3 "Atomic" + gate boundary (unchanged division, restated)
- Cross-file atomic = **WAL-backed all-or-nothing on recovery** (no multi-file syscall), **file-first**
  ordering — the graph leg never leads durable file state.
- **bage gate = parse floor** (staged bytes must parse) + **Hylla-configured fmt/lint hooks bage
  executes**. **Hylla owns project compile/run, tests + `-race`, and commit timing; bage never runs
  the build or tests.** The `Prepare`/`Commit` split hands Hylla the commit-timing lever.

### 5.4 Read + diagnostics
- **`show`** — returns a file's region + `region_hash` map (addressable-block read view). Standalone/
  MCP-facing; in integrated mode Hylla's graph is the read side, so this is optional for Hylla.
- **Diagnostics** — post edit/move, bage surfaces LSP `publishDiagnostics` + parse result in the
  result envelope; **Hylla decides** what to do (e.g. route a fix, block enrichment).

### 5.5 SPEC-delta impact
Adds to the `BAGE_INTEGRATION_PLAN_ADJUSTMENT.md` delta set: create→ingest-N, delete→close-versions,
move→re-identify (extends §5), mixed-op→one-mutation, and confirms the §8b gate/enrichment ordering.
See that file's file-lifecycle section.

---

## 6. Read, serialization, and the error taxonomy — SHIPPED in bage v0.3.0–v0.4.0

Shipped (bage `ADR-0005` + `SPEC.md` §11). For Hylla the read + formats are mostly *optional*
(Hylla holds content in its node and works the structs directly), but the **error taxonomy is
load-bearing** for any coordinator/wrapper that branches on a failure.

### 6.1 Read API (library — content-anchored)
```go
func bage.ReadBlocks(opened *bage.OpenedFile, includeContent bool) []bage.Block  // OpenedFile-level primitive
func (*Editor) Read(ctx, path string, opts bage.ReadOptions) (bage.ReadResult, error)
type bage.ReadOptions = // {IncludeContent bool; Symbol string; Line, EndLine, StartByte, EndByte int}
type bage.Block       = // flat: {Kind, Name, StartLine, EndLine, StartByte, EndByte, RegionHash, Content}
type bage.ReadResult  = // {Path, Lang, RawHash, NormHash, Blocks []Block}
```
- Addressing is mutually exclusive: whole-file, `Symbol` (name match), line, or byte range.
  `IncludeContent` is opt-in — Hylla, holding content in its node, leaves it off and uses
  structure + `RegionHash` (byte-identical to the node hash; same single-source as §1.1).
- `Block` is **flat** (not embedded) so JSON is snake_case and a block slice renders as compact
  tabular TOON. Hylla consumes the structs directly; serialization (§6.2) is the MCP/CLI edge.

### 6.2 Output formats (the MCP/CLI edge — `pkg/render`)
`render.Emit(w, render.Format, v)` + `render.ParseFormat`; `text | json | toon`. Every CLI verb
takes `--format` (default `text`); `toon` (`toon-format/toon-go`) is a compact tabular encoding
~30–60% fewer tokens than JSON for the uniform block array. Library consumers (Hylla) don't need
this — they hold the structs — but an MCP wrapper around Båge does.

### 6.3 Error taxonomy (load-bearing for a coordinator)
```go
type bage.Kind          = // "conflict" | "drift" | "exists" | "not-found" | "usage" | "io"
type bage.ErrorEnvelope = // {Kind, Path, Message}
func bage.KindOf(err error) bage.Kind
func bage.Envelope(err error) bage.ErrorEnvelope
```
- Re-exported from `pkg/bage` (no `internal/*` import needed). A coordinator branches on
  `KindOf(err)` instead of `errors.Is` chains + message parsing. `ConflictError` now distinguishes
  a region **conflict** from raw_hash **drift** (both still satisfy `errors.Is(err, ErrConflict)`).
- On the CLI, a failed verb with `--format json` emits the `ErrorEnvelope` JSON so a wrapper reads
  `kind` directly.

### 6.4 Parse floor is lenient (decided)
The create/apply parse floor **accepts** tree-sitter ERROR/MISSING-node trees (an agent may write
broken intermediate states mid-refactor); only bytes that produce no tree at all are rejected.
`diagnose` surfaces the defects and **Hylla owns project correctness** (compile/run/tests/timing).
