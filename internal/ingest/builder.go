// Package ingest is the structural ingest pipeline: it turns a repository path
// into a hierarchical graph of code nodes and structural containment edges and
// persists them through the language-neutral StoragePort.
//
// The package is split into three concerns:
//
//   - builder.go — the PURE transform from a parser DTO (ports.ParsedFile plus
//     the file's raw bytes) into ports.Node / ports.Edge values. No I/O, no
//     ports beyond the value types, fully deterministic and table-testable.
//   - walker.go — repository enumeration: filepath.WalkDir with deterministic
//     sorted output and the standard vendor/.git/node_modules skips.
//   - runner.go — orchestration: UpsertArtifact, walk, ParseFiles (batched),
//     build, WriteNodes, WriteEdges.
//
// Hexagonal boundary (SPEC §1.1.5): this package imports ONLY internal/core and
// internal/ports — never a concrete adapter. The bage parser and DGraph storage
// adapters are injected as ports.ParserPort / ports.StoragePort by the caller
// (and wired only in the integration test). The lone exception is the shared
// hash helpers in internal/core (RawFileHash / NormFileHash / RegionHash), which
// are pure functions in the core value package, not an adapter.
package ingest

import (
	"crypto/sha256"
	"encoding/hex"
	"sort"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// algoProvenance is the structural-ingest algorithm tag stamped onto every node
// and edge this package emits. It identifies the producer so downstream
// trust-filtering and re-ingest can reproduce the computation per SPEC §4.1.
// The "@v0" suffix versions the structural pass; a future change to the node /
// edge shape bumps it so stale rows are distinguishable.
const algoProvenance = "structural-ingest@v0"

// relationContains is the structural containment RelationKind used for every
// edge this package emits. It mirrors the SPEC §6.7.5 / §4.7 `code.contains`
// structural edge (child-direction `contains`): a file contains its top-level
// declarations, and a container type contains its methods / fields. EXTRACTED
// tier because the relationship is read directly off the tree-sitter structure.
const relationContains = "code.contains"

// buildResult bundles the nodes and edges produced for one file so the runner
// can accumulate them across a batch before issuing WriteNodes / WriteEdges.
type buildResult struct {
	nodes []ports.Node
	edges []ports.Edge
}

// kindForDecl maps a parser-supplied declaration Kind (bage's grammar node kind,
// e.g. "function_declaration", "type_declaration") to a SPEC §6.2 catalog kind
// string WITHOUT the "code." prefix. The prefix is added by the caller.
//
// The mapping is intentionally small and explicit: it covers the Go grammar
// kinds bage.Outline currently emits and the common cross-language spellings,
// falling back to "Block" (the SPEC §4.7 universal core block container) for any
// kind it does not recognize. Falling back to a valid catalog kind rather than
// erroring keeps ingest lossless — an unrecognized declaration still becomes an
// addressable node — while a recognized kind gets its precise catalog family so
// kind-filtered queries (SPEC §6.2 is-a hierarchy) work.
func kindForDecl(declKind string) string {
	switch declKind {
	case "function_declaration", "func", "function":
		return "Function"
	case "method_declaration", "method":
		return "Method"
	case "type_declaration", "struct", "struct_type", "type":
		return "Struct"
	case "interface", "interface_type":
		return "Interface"
	case "const", "const_declaration", "constant":
		return "Constant"
	case "var", "var_declaration", "variable":
		return "Variable"
	case "field", "field_declaration":
		return "Field"
	case "import", "import_declaration":
		return "Import"
	default:
		return "Block"
	}
}

// visibilityForName infers the universal-code visibility enum (SPEC §4.2.2 /
// §6.7.5) from a declaration name. The rule is the language-neutral
// approximation appropriate to structural ingest without a language server: a
// name whose first rune is an uppercase ASCII letter is "public" (Go's export
// rule, also the common convention in many languages), otherwise "private".
// An empty name yields "unknown" — fail-soft to the catalog's explicit
// not-determinable value rather than guessing.
func visibilityForName(name string) string {
	if name == "" {
		return "unknown"
	}
	r := name[0]
	if r >= 'A' && r <= 'Z' {
		return "public"
	}
	return "private"
}

// slugify lowercases a string and replaces every run of non-alphanumeric bytes
// with a single hyphen, trimming leading/trailing hyphens. It mirrors the SPEC
// §6.9 slug rule and is used to make node IDs filesystem- and URL-safe without
// colliding on punctuation. An empty or all-punctuation input yields "".
func slugify(s string) string {
	var b strings.Builder
	prevHyphen := false
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case c >= 'A' && c <= 'Z':
			b.WriteByte(c + ('a' - 'A'))
			prevHyphen = false
		case (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9'):
			b.WriteByte(c)
			prevHyphen = false
		default:
			if !prevHyphen && b.Len() > 0 {
				b.WriteByte('-')
				prevHyphen = true
			}
		}
	}
	return strings.TrimRight(b.String(), "-")
}

// declNodeID builds a deterministic, collision-free node ID for a declaration.
// Inspired by the SPEC §6.9 hierarchical-ID scheme (NOT ta-using): the ID is a
// path-shaped string scoping the decl to its file, kind, optional container
// type, name, and ordinal index. The index guarantees uniqueness even when two
// anonymous or identically-named declarations share a file (SPEC §6.9 same-name
// disambiguation). Format:
//
//	<file-rel>#<kind>/<container-slug>/<name-slug>/<index>
//
// The container-slug segment is omitted (rendered as "_") when the declaration
// is free-standing. fileRel is the artifact-relative file path so the ID is
// stable across absolute-path differences between machines.
func declNodeID(fileRel, kind, container, name string, index int) string {
	containerSeg := slugify(container)
	if containerSeg == "" {
		containerSeg = "_"
	}
	nameSeg := slugify(name)
	if nameSeg == "" {
		nameSeg = "anon"
	}
	return fileRel + "#" + slugify(kind) + "/" + containerSeg + "/" + nameSeg + "/" + itoa(index)
}

// fileNodeID builds the deterministic node ID for a file node: the
// artifact-relative path suffixed with "#file". Distinct from any decl ID
// (which carries a kind segment after "#") so a file and a declaration in it
// never collide.
func fileNodeID(fileRel string) string {
	return fileRel + "#file"
}

// itoa renders a non-negative int as decimal without importing strconv into the
// hot path's surface. Kept local + tiny; index values are always >= 0.
func itoa(n int) string {
	if n == 0 {
		return "0"
	}
	var buf [20]byte
	i := len(buf)
	for n > 0 {
		i--
		buf[i] = byte('0' + n%10)
		n /= 10
	}
	return string(buf[i:])
}

// lineByteOffsets returns a slice where element i is the byte offset of the
// start of (0-based) line i within src. The slice has one entry per line plus a
// trailing sentinel equal to len(src) so a lookup for the last line's end never
// indexes out of range. It is the bridge across the position/coordinate gap:
// ports.Decl ranges are LINE/COLUMN (0-based) but core.Position needs byte
// offsets, so the builder maps a decl's line span to a byte span through this
// index.
func lineByteOffsets(src []byte) []int {
	offsets := make([]int, 1, 1+strings.Count(string(src), "\n"))
	offsets[0] = 0
	for i := range len(src) {
		if src[i] == '\n' {
			offsets = append(offsets, i+1)
		}
	}
	offsets = append(offsets, len(src))
	return offsets
}

// byteForLineCol maps a 0-based (line, column) coordinate to an absolute byte
// offset using the offsets table from lineByteOffsets. Out-of-range lines clamp
// to the file's end so a malformed parser range can never produce an offset
// outside [0, len(src)] — fail-soft to a valid in-bounds offset rather than
// panicking, since the position is secondary metadata, not a correctness gate.
func byteForLineCol(offsets []int, line, col int, srcLen int) int {
	if line < 0 {
		line = 0
	}
	// offsets has len(lines)+1 entries (the trailing sentinel == srcLen).
	if line >= len(offsets) {
		return srcLen
	}
	off := max(0, min(offsets[line]+col, srcLen))
	return off
}

// BuildFile is the pure transform at the heart of the ingest pipeline. Given a
// parsed file, the file's raw bytes, the owning artifact ref, and the caller's
// version + timestamp, it returns one file node, one node per declaration, and
// the structural containment edges connecting them.
//
// Determinism: BuildFile performs no I/O and reads no clock — the timestamp and
// version are caller-supplied — so identical inputs always yield byte-identical
// outputs (modulo map ordering, of which there is none here). This is what makes
// the builder table-testable in isolation from the parser and storage adapters.
//
// fileRel is the artifact-relative path used to derive stable node IDs; pf.Path
// (the absolute path) is recorded in FilePath for filesystem round-trips. The
// returned nodes already satisfy NodeCore.Validate (Kind has the "code." prefix,
// CodeExt is set, every Position-bearing node has FilePath) and the edges
// satisfy Edge.Validate (scoped ArtifactRef, non-empty endpoints, EXTRACTED
// tier), so the runner can write them without further massaging.
func BuildFile(
	pf ports.ParsedFile,
	src []byte,
	ref core.ArtifactRef,
	version core.Version,
	now time.Time,
) buildResult {
	offsets := lineByteOffsets(src)
	srcLen := len(src)

	languageID := langIDForPath(pf.Path)
	fileRawHash := core.RawFileHash(src)
	fileNormHash := core.NormFileHash(src)

	fileID := fileNodeID(fileRel(pf, ref))
	rel := fileRel(pf, ref)

	// File node: the structural root for this file's declarations. Its Position
	// spans the whole file so a consumer can extract the file's bytes from the
	// node alone.
	filePos := &core.Position{
		StartByte: 0,
		EndByte:   srcLen,
		StartLine: 1,
		EndLine:   lineCount(offsets),
		StartCol:  0,
		EndCol:    0,
	}
	fileNode := ports.Node{
		Core: ports.NodeCore{
			ID:           fileID,
			ArtifactRef:  ref,
			Version:      version,
			Kind:         "code.File",
			Content:      string(src),
			Docstring:    pf.Doc,
			Language:     languageID,
			Position:     filePos,
			FilePath:     pf.Path,
			RegionHash:   core.RegionHash(src),
			FileRawHash:  fileRawHash,
			FileNormHash: fileNormHash,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		CodeExt: &ports.CodeNodeExt{
			PackageImportPath: pf.PackageImportPath,
			LanguageID:        languageID,
			Signature:         "",
			Visibility:        "unknown",
		},
	}

	res := buildResult{
		nodes: make([]ports.Node, 0, 1+len(pf.Decls)),
		edges: make([]ports.Edge, 0, len(pf.Decls)),
	}
	res.nodes = append(res.nodes, fileNode)

	// declIDByContainer maps a container-type slug to the node ID of the decl
	// that declares that type, so a method/field whose ContainerType names a
	// type in this same file links to its container rather than the file. Built
	// in a first pass over type-like decls; consumed in the edge pass.
	declIDByName := make(map[string]string, len(pf.Decls))

	for i, d := range pf.Decls {
		catalogKind := kindForDecl(d.Kind)
		id := declNodeID(rel, catalogKind, d.ContainerType, d.Name, i)

		startByte := byteForLineCol(offsets, d.BodyRange.Start.Line, d.BodyRange.Start.Column, srcLen)
		endByte := byteForLineCol(offsets, d.BodyRange.End.Line, d.BodyRange.End.Column, srcLen)
		endByte = max(endByte, startByte)
		region := src[startByte:endByte]

		pos := &core.Position{
			StartByte: startByte,
			EndByte:   endByte,
			StartLine: d.BodyRange.Start.Line + 1,
			EndLine:   d.BodyRange.End.Line + 1,
			StartCol:  d.BodyRange.Start.Column,
			EndCol:    d.BodyRange.End.Column,
		}

		node := ports.Node{
			Core: ports.NodeCore{
				ID:           id,
				ArtifactRef:  ref,
				Version:      version,
				Kind:         "code." + catalogKind,
				Content:      string(region),
				Docstring:    d.Doc,
				Language:     languageID,
				Position:     pos,
				FilePath:     pf.Path,
				RegionHash:   core.RegionHash(region),
				FileRawHash:  fileRawHash,
				FileNormHash: fileNormHash,
				CreatedAt:    now,
				UpdatedAt:    now,
			},
			CodeExt: &ports.CodeNodeExt{
				PackageImportPath: pf.PackageImportPath,
				LanguageID:        languageID,
				Signature:         signatureFor(d),
				Visibility:        visibilityForName(d.Name),
			},
		}
		res.nodes = append(res.nodes, node)

		// Record container-defining decls (those WITHOUT a container of their
		// own — a free-standing type) so member decls can find their parent.
		if d.ContainerType == "" && d.Name != "" {
			declIDByName[slugify(d.Name)] = id
		}
	}

	// Edge pass: emit containment edges. A member decl (ContainerType set, and
	// its container resolves to a decl in this file) is contained by its
	// container type; every other decl is contained directly by the file.
	for i, d := range pf.Decls {
		catalogKind := kindForDecl(d.Kind)
		childID := declNodeID(rel, catalogKind, d.ContainerType, d.Name, i)

		parentID := fileID
		if d.ContainerType != "" {
			if cid, ok := declIDByName[slugify(d.ContainerType)]; ok {
				parentID = cid
			}
		}

		res.edges = append(res.edges, ports.Edge{
			SourceNodeID:   parentID,
			TargetNodeID:   childID,
			RelationKind:   relationContains,
			AlgoProvenance: algoProvenance,
			AlgoConfidence: 1.0,
			ArtifactRef:    ref,
			Version:        version,
			ConfidenceTier: ports.EXTRACTED,
		})
	}

	return res
}

// langIDForPath maps a file path to a language identifier string using its
// extension. It is the PURE, adapter-free language tag the builder stamps onto
// NodeCore.Language and CodeNodeExt.LanguageID. Keeping the mapping local (a
// small extension table rather than a call into the bage adapter) preserves the
// hexagonal invariant: builder.go depends only on internal/core + internal/ports.
// The runner can override with the parser's richer LangForPath when it has the
// adapter in hand, but the structural transform never needs the adapter to label
// a node's language. Unknown extensions yield "" — an explicitly empty, valid
// Language per the NodeCore contract — rather than a guessed tag.
func langIDForPath(path string) string {
	lower := strings.ToLower(path)
	switch {
	case strings.HasSuffix(lower, ".go"):
		return "go"
	case strings.HasSuffix(lower, ".ts"), strings.HasSuffix(lower, ".tsx"):
		return "typescript"
	case strings.HasSuffix(lower, ".js"), strings.HasSuffix(lower, ".jsx"):
		return "javascript"
	case strings.HasSuffix(lower, ".py"):
		return "python"
	case strings.HasSuffix(lower, ".rs"):
		return "rust"
	case strings.HasSuffix(lower, ".java"):
		return "java"
	case strings.HasSuffix(lower, ".c"), strings.HasSuffix(lower, ".h"):
		return "c"
	case strings.HasSuffix(lower, ".md"), strings.HasSuffix(lower, ".markdown"):
		return "markdown"
	case strings.HasSuffix(lower, ".toml"):
		return "toml"
	case strings.HasSuffix(lower, ".json"):
		return "json"
	default:
		return ""
	}
}

// signatureFor derives a best-effort display signature for a declaration. With
// only the structural DTO available (no language server), the signature is the
// declaration's name — a stable, language-neutral placeholder. Per SPEC §4.2.2
// the empty string is permitted; we prefer the name over empty so the display
// surface has something addressable, and a later LSP-backed drop can enrich it.
func signatureFor(d ports.Decl) string {
	return d.Name
}

// fileRel returns the artifact-relative file path for node-ID derivation. The
// parser supplies an absolute Path; we strip the artifact ID prefix when the
// path is rooted under it, otherwise fall back to the basename-bearing tail so
// IDs stay short and machine-independent. A deterministic hash suffix is NOT
// needed because the full relative path already disambiguates files.
func fileRel(pf ports.ParsedFile, ref core.ArtifactRef) string {
	p := pf.Path
	// Normalize separators defensively; ingest targets POSIX paths.
	p = strings.ReplaceAll(p, "\\", "/")
	if ref.ArtifactID != "" {
		if idx := strings.Index(p, ref.ArtifactID); idx >= 0 {
			tail := strings.TrimPrefix(p[idx+len(ref.ArtifactID):], "/")
			if tail != "" {
				return tail
			}
		}
	}
	return strings.TrimPrefix(p, "/")
}

// lineCount returns the 1-based count of lines represented by an offsets table
// from lineByteOffsets. offsets has len(lines)+1 entries (trailing sentinel), so
// the line count is len(offsets)-1, clamped to at least 1.
func lineCount(offsets []int) int {
	n := len(offsets) - 1
	if n < 1 {
		return 1
	}
	return n
}

// sortNodesByID sorts a node slice by NodeCore.ID in place, giving the runner a
// deterministic write order independent of map iteration or walk timing. Exposed
// for the runner; kept here beside the other pure helpers.
func sortNodesByID(nodes []ports.Node) {
	sort.Slice(nodes, func(i, j int) bool { return nodes[i].Core.ID < nodes[j].Core.ID })
}

// contentHashForArtifact computes a stable content hash over the sorted set of
// file-relative paths in an ingest run. It feeds ArtifactMeta.ContentHash so a
// re-ingest of the same file set is recognizable. SHA-256 of the joined sorted
// paths is sufficient for this coarse dedup signal (the per-node region hashes
// carry the fine-grained drift detection).
func contentHashForArtifact(fileRels []string) string {
	sorted := make([]string, len(fileRels))
	copy(sorted, fileRels)
	sort.Strings(sorted)
	h := sha256.Sum256([]byte(strings.Join(sorted, "\n")))
	return hex.EncodeToString(h[:])
}
