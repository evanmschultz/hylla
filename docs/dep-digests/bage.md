# bage — DIGEST IS STALE, PINNED TAG IS `v0.10.0`

> **This digest documents `v0.7.0`. `Cargo.toml:47` pins `tag = "v0.10.0"`.** HYLLA.md §7 requires
> reading `HYLLA_NODE_CONTRACT.md` in the bage repo AT THE PINNED TAG, never at `main` and never from
> a digest that has fallen behind. Three places send readers here — `Cargo.toml:46`,
> `crates/hylla-model/src/locator.rs:169`, `crates/hylla-ingest/src/builder/ids.rs:5` — so treat
> everything below as v0.7.0-era until it is re-derived against v0.10.0.
>
> **The `Session` signatures below are v0.7.0's.** From v0.10.0 the WAL is one file per intent,
> bage undoes a failed op itself, and `Session::recover` returns a `RecoverReport` of paths it left
> as found. The contract is bage's `SPEC.md` §4.6-4.7 at the pinned tag.
>
> The normalization order and xxh64 parity vectors below are version-independent constants and are
> still correct; the API surface is what may have moved.

# bage v0.7.0 (as captured) — API consumption digest (current, verified 2026-07-07)

`bage` is a **from-scratch pure-Rust** tree-sitter parsing + region-anchored editing crate.
Library-first with a thin CLI. Synchronous (Hylla wraps async). No CGO, no Go.

> Stale-doc warning: `HYLLA_NODE_CONTRACT.md` §5/§7/§9, `HANDOFF.md`, `R_SHIP_HANDOFF.md`
> describe the retired Go/CGO era (mage, `pkg/bage`, CGO grammars). The §1–§4 DATA CONTRACT
> (fields, two-hash gate, normalization rule, parity vectors) is still authoritative and
> byte-identical; ignore the Go implementation-path prose. Build gates are plain cargo.

## Depend on it
```toml
bage = { git = "https://github.com/hylla-io/bage", tag = "v0.7.0" }
```
edition 2024. `lib.rs` = `pub mod atomicwrite|clipboard|edit|editor|format|hashing|inspect|lsp|normalize|parser|region|render|session|wal;` (path in directly). Core deps: tree-sitter 0.26.10, xxhash-rust 0.8.16 (xxh64), serde 1, thiserror 2, lsp-types 0.97, base64 0.22, tempfile 3.

## Parsing — `bage::parser`
```rust
pub trait ParserPort: Send + Sync {
    fn parse(&self, lang: Lang, src: &[u8]) -> Result<Tree, ParseError>;
    fn parse_incremental(&self, lang: Lang, src: &[u8], old: &mut Tree, edit: InputEdit) -> Result<Tree, ParseError>;
    fn changed_ranges(&self, old: &Tree, new: &Tree) -> Vec<ByteRange>;
}
pub struct Adapter; impl Adapter { pub fn new() -> Adapter; } // registers all 20 grammars
pub struct Tree { pub root: Node, pub source: Vec<u8>, /* native: Option<ts::Tree> */ }
pub struct Node { pub kind: String, pub start_byte: usize, pub end_byte: usize,
    pub start_point: Point, pub end_point: Point, pub named: bool, pub missing: bool, pub children: Vec<Node> }
// Point { row: usize, col: usize } 0-based UTF-8 byte col
```
`Lang::for_path(path) -> Lang` is TOTAL (unknown => `Lang::Text` lossless fallback: whole file = `document` node, one `line` child per line). Also `Lang::from_name`, `Lang::name`, `Lang::ALL` (21 variants).
Grammars (20): Go, TypeScript, TSX, JavaScript, Python, Rust, Java, C, C++, C#, Ruby, JSON, HTML, CSS, YAML, TOML(-ng), XML, Makefile, Bash, Markdown + `Text`.
Parsing is not ingesting: Hylla's MVP code languages are Rust, TypeScript/TSX, JavaScript, Python and Go. C, C++, C#, Java and Ruby parse here but have no Hylla declaration, so their ingest refuses (SPEC INV-218).
File convenience: `bage::inspect::open_file(path) -> OpenedFile { path, lang, tree }`.

## Declaration outline — `bage::inspect`
```rust
pub struct Block { pub kind: String, pub name: String, // "line"/"range" for text/byte reads
    pub start_line: usize, pub end_line: usize, pub start_byte: usize, pub end_byte: usize,
    pub region_hash: String, #[serde(default, skip_serializing_if="String::is_empty")] pub content: String }
// outline() / read_blocks() reduce a Tree to declaration-level Blocks with region_hash anchors.
```
GOTCHA: outline is EMPTY (blocks=0) for data grammars (JSON/YAML/TOML/XML/HTML/CSS) — only
line/byte addressing + whole-file hashing work there. bage supplies the byte-anchored node
skeleton + hashes; **containment/reference/import edges are Hylla's to build.**

## Region-anchor / xxHash64 contract — `bage::{region,hashing,normalize}`
```rust
pub struct Region { pub path: String, pub start_byte: i64, pub end_byte: i64, // or LINE_SENTINEL(-1)
    pub start_line: i64, pub end_line: i64, pub start_col: i64, pub end_col: i64,
    pub region_hash: String } // xxHash {:016x} of NORMALIZED region bytes, "" = authoritative range
pub const LINE_SENTINEL: i64 = -1;
pub struct FileAnchor { pub path: String, pub raw_hash: String, pub norm_hash: String }

// hashing: canonical encoding IS the cross-system contract: format!("{:016x}", xxh64(b, 0)) seed=0
pub trait Hasher: Send + Sync { fn sum(&self, b: &[u8]) -> String; }
pub struct XxHasher; pub struct FnvHasher; // Fnv = non-cross-system fallback
pub fn raw_hash(h: &dyn Hasher, raw: &[u8]) -> String;       // h.sum(raw)
pub fn norm_hash(h: &dyn Hasher, raw: &[u8]) -> String;      // h.sum(&normalize(raw))
pub fn hash_region(src: &[u8], start: usize, end: usize) -> String; // norm_hash of src[start..end], XxHasher
pub fn file_anchor(h: &dyn Hasher, path: &str, raw: &[u8]) -> FileAnchor;
pub fn normalize(b: &[u8]) -> Vec<u8>;
```
NORMALIZATION (order load-bearing for idempotency — Hylla MUST match byte-for-byte):
1. drop every `\r`  2. strip trailing `[ \t\r]` before each `\n` and at EOF  3. LAST strip ALL leading UTF-8 BOMs (EF BB BF).
PARITY VECTORS (pin in cross-system tests): `xxh64("")=ef46db3751d8e999`, `xxh64("hello world\n")=5215e13b207d6d8c`.
For `v4="a \t\r\nb\r\n\xEF\xBB\xBFc  \n"`: raw=`ea797be75ac87c05`, norm=`eff696b098387009`, normalize(v4)=`"a\nb\n\xEF\xBB\xBFc\n"`.

Region resolution (drift/conflict engine):
```rust
pub enum ResolveStatus { Exact, Shifted, Conflict, Ambiguous }
pub fn resolve(p: &dyn ParserPort, lang: Lang, live: &[u8], r: &Region) -> Result<(usize, usize, ResolveStatus), ResolveError>;
pub enum DriftStatus { Valid, WhitespaceOnly, Real }
pub fn check_drift(h: &dyn Hasher, live: &[u8], expected_raw: &str, expected_norm: &str) -> DriftStatus;
```
empty region_hash => range authoritative (Exact); else bytes-at-offset hash match => Exact; else
reparse & match hash vs every CST node — exactly one => Shifted (use new offset); zero => Conflict
(reject); >1 => Ambiguous (reject, never guesses).

## Two-phase edit (GDD leg) — `bage::session::Session` / `bage::editor::Editor`
```rust
pub struct Session; impl Session {
    pub fn new(parser: Box<dyn ParserPort>, hasher: Box<dyn Hasher>, wal_dir: PathBuf) -> Session;
    pub fn prepare(&self, edits: &[region::Edit], anchors: &[FileAnchor]) -> Result<Plan, SessionError>; // OPTIMISTIC, no lock; only WAL written
    pub fn commit(&self, plan: &Plan) -> Result<Vec<EditResult>, SessionError>; // ATOMIC, per-file lock, re-reads+re-resolves
    pub fn rollback(&self, plan: &mut Plan) -> Result<(), SessionError>;
    pub fn recover(&self, dir: &Path) -> Result<(), SessionError>;
    pub fn create_file(&self, path: &str, content: &str, lang: Option<Lang>) -> Result<EditResult, SessionError>;
    pub fn delete_file(&self, path: &str, expected_raw_hash: &str) -> Result<DeleteResult, SessionError>;
    pub fn move_file(&self, from: &str, to: &str, expected_raw_hash: &str) -> Result<MoveResult, SessionError>;
    pub fn apply_batch(&self, ops: &[Op]) -> Result<Vec<BatchResult>, SessionError>; // heterogeneous all-or-nothing
}
pub struct Edit { pub region: Region, pub new_text: String }
pub struct EditResult { pub path: String, pub changed_start: usize, pub changed_end: usize,
    pub new_region_hash: String, pub new_file_raw_hash: String, pub new_file_norm_hash: String,
    pub new_start_line: usize, pub new_end_line: usize } // the write-back contract
pub enum Op { Edit(region::Edit), Create{path,content,lang}, Delete{path,expected_raw_hash}, Move{from,to,expected_raw_hash} }
// SessionError::kind() -> stable kebab Kind: conflict|drift|exists|not-found|usage|io
// session::envelope(&err) -> ErrorEnvelope { kind, path, message }
```
`Editor` = recommended facade: `Editor::open(Config { lang, hasher, formatter, linter, wal_dir /*REQUIRED*/, lsp_command })`
wraps the same ops + `read/rename/copy/cut/paste`. `ground_edits(file_edits, hasher) -> (Vec<Edit>, Vec<FileAnchor>)` helper.
Default hasher `XxHasher`. Concurrency: same-file commits serialize on a lock; cross-file parallel; deadlock-free via sorted acquisition.

## Gotchas
- Lenient parse floor: tree-sitter is error-tolerant — `create`/`apply` ACCEPT broken syntax (tree with ERROR/missing nodes). Only "no tree at all" is rejected. Run your own lint gate if you need correctness.
- Whole-file replace: use `apply --all` (spans [0,len), no region_hash); `--lines 1-N` leaves a stale tail.
- Columns: Region/Node col = 0-based UTF-8 byte; LSP rename --col = 0-based UTF-16 (converted at LSP boundary only).
- LSP container tests gated behind `BAGE_DOCKER_LSP=1` + Docker; unit/property/concurrency tests run under plain `cargo test`.
