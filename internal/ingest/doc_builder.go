package ingest

import (
	"context"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// DocParserPort is the consumer-side seam the runner uses to turn a markdown /
// doc file into the ordered DocSection slice BuildDoc consumes. It is declared
// here (the consumer package) per the Go consumer-side-interface idiom and the
// hexagonal invariant: ingest depends on this local interface, and a doc adapter
// (e.g. internal/adapters/doc/markdown projected into DocSection form) satisfies
// it without ingest importing the adapter. ParseDoc must return sections in
// document order with absolute byte offsets into src.
type DocParserPort interface {
	ParseDoc(ctx context.Context, path string, src []byte) ([]DocSection, error)
}

// isDocPath reports whether path routes to the doc ingest path rather than the
// code path. The split is by extension: markdown files (.md, .markdown) are
// doc-tier and produce doc.File / doc.Section nodes; everything else stays on the
// code path. Keeping the predicate here beside BuildDoc localizes the routing
// rule the runner consults.
func isDocPath(path string) bool {
	lower := strings.ToLower(path)
	return strings.HasSuffix(lower, ".md") || strings.HasSuffix(lower, ".markdown")
}

// loaderExtensions is the set of file extensions routed to the LOSSLESS doc
// LOADER path (ports.DocLoader) rather than the text-structural doc-parser path.
// These are binary, non-byte-addressable formats whose ingest produces a
// raw-blob anchor plus a per-page text + image decomposition (SPEC §6.6.6).
// It is a slice (not a single suffix check) so a later format — e.g. ".epub" —
// is added by appending one entry, keeping isLoaderPath's call sites untouched.
var loaderExtensions = []string{".pdf"}

// isLoaderPath reports whether path routes to the LOSSLESS doc-loader path:
// a binary document (today, a PDF) that ports.DocLoader decomposes into a
// doc.Doc node (carrying the raw-bytes blob ref) plus one doc.Page node per
// page (each carrying its rendered-image blob ref + extracted text), per SPEC
// §6.6.6. It is distinct from isDocPath (text/markdown structural ingest):
// loader-path files are never byte-addressable, so their nodes carry blob refs
// instead of inline byte regions. Keeping the predicate here beside isDocPath
// localizes every routing rule the runner consults.
func isLoaderPath(path string) bool {
	lower := strings.ToLower(path)
	for _, ext := range loaderExtensions {
		if strings.HasSuffix(lower, ext) {
			return true
		}
	}
	return false
}

// relationDocContains is the structural containment RelationKind stamped on every
// edge the doc path emits. It mirrors the SPEC §6.7.5 / §4.7 `doc.contains`
// structural edge (child-direction `contains`): a doc.File contains its top-level
// sections, and a section contains the subsections nested beneath it by heading
// depth. EXTRACTED tier because the relationship is read directly off the
// document's structural heading tree, not inferred.
const relationDocContains = "doc.contains"

// DocSection is the minimal heading record the doc path consumes per markdown /
// doc file. It is the language-neutral DTO the routing seam hands to BuildDoc:
// one entry per ATX/Setext heading in document order, carrying the heading depth
// (1-6), its title text, and the byte region of the section's body.
//
// Keeping this a local ingest-package type (rather than a ports type) preserves
// the hexagonal invariant — the doc adapter projects its parser-specific result
// into this shape at the seam, and the pure builder never imports an adapter.
type DocSection struct {
	// Level is the heading depth, 1-6, matching Markdown ATX heading levels.
	// Drives both DocNodeExt.HeadingLevel and the §6.9 slug-chain nesting.
	Level int

	// Title is the heading's literal text (e.g. "Quick Start"). Slugified per
	// SPEC §6.9 to form the section's ID segment.
	Title string

	// StartByte / EndByte bound the section's source region within the file's
	// raw bytes. Used for the node Position and RegionHash. EndByte >= StartByte.
	StartByte int
	EndByte   int
}

// BuildDoc is the pure transform at the heart of the doc ingest path, mirroring
// BuildFile for the code path. Given the ordered headings of one markdown / doc
// file, the file's raw bytes, the owning artifact ref, and the caller's version +
// timestamp, it returns one doc.File node, one doc.Section node per heading, and
// the structural doc.contains edges connecting them by heading nesting.
//
// Containment follows heading depth, NOT document order: a section is contained
// by the nearest preceding section of a strictly shallower level; a section with
// no shallower ancestor is contained directly by the file. This produces the
// section→subsection tree (## under #, ### under ##) the SPEC §6.9 slug-chain ID
// encodes, rather than a flat file→section list.
//
// IDs are SPEC §6.9 hierarchical: the file node is "<file-rel>#doc", and each
// section is "<file-rel>#doc/<slug-chain>" where the slug-chain is the slugified
// titles of the section and every shallower ancestor joined by "/". Same-title
// siblings under the same parent get a positional "-2", "-3" suffix per the §6.9
// intra-file disambiguation rule.
//
// Determinism: BuildDoc performs no I/O and reads no clock — version and now are
// caller-supplied — so identical inputs yield identical outputs, keeping it
// table-testable in isolation from any parser or storage adapter.
func BuildDoc(
	fileRelPath string,
	filePath string,
	sections []DocSection,
	src []byte,
	ref core.ArtifactRef,
	version core.Version,
	now time.Time,
) buildResult {
	offsets := lineByteOffsets(src)
	srcLen := len(src)

	fileID := fileRelPath + "#doc"
	fileNode := ports.Node{
		Core: ports.NodeCore{
			ID:          fileID,
			ArtifactRef: ref,
			Version:     version,
			Kind:        "doc.File",
			Content:     string(src),
			Language:    "", // structural ingest does not detect natural language; "" is the explicit unknown per NodeCore contract
			Position: &core.Position{
				StartByte: 0,
				EndByte:   srcLen,
				StartLine: 1,
				EndLine:   lineCount(offsets),
			},
			FilePath:     filePath,
			RegionHash:   core.RegionHash(src),
			FileRawHash:  core.RawFileHash(src),
			FileNormHash: core.NormFileHash(src),
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		DocExt: &ports.DocNodeExt{HeadingLevel: 0},
	}

	res := buildResult{
		nodes: make([]ports.Node, 0, 1+len(sections)),
		edges: make([]ports.Edge, 0, len(sections)),
	}
	res.nodes = append(res.nodes, fileNode)

	// ancestor tracks the open slug-chain + node ID per heading level so each new
	// section resolves its parent (nearest strictly-shallower open section) and
	// its full slug-chain. seenChainCount tracks how many times each base chain
	// has been attempted (for generating candidate suffixes), while emittedChains
	// tracks the FINAL assigned chains so that auto-generated suffix candidates
	// can be checked for prior occupancy.
	//
	// The collision scenario the dual-map solves: sections [Overview, Overview 2,
	// Overview] — "Overview 2" naturally slugifies to "overview-2", and the second
	// "Overview" would naively auto-disambiguate to "overview-2" as well, producing
	// a silent duplicate ID. By checking every candidate against emittedChains we
	// keep incrementing until the final chain is unique across both naturally and
	// auto-disambiguated slugs.
	type openSection struct {
		level int
		chain string
		id    string
	}
	var stack []openSection
	seenChainCount := make(map[string]int, len(sections))
	emittedChains := make(map[string]struct{}, len(sections))

	for _, s := range sections {
		level := s.Level
		// Pop any open sections at >= this level: they cannot contain us.
		for len(stack) > 0 && stack[len(stack)-1].level >= level {
			stack = stack[:len(stack)-1]
		}

		parentID := fileID
		parentChain := ""
		if len(stack) > 0 {
			parentID = stack[len(stack)-1].id
			parentChain = stack[len(stack)-1].chain
		}

		seg := slugify(s.Title)
		if seg == "" {
			seg = "section"
		}
		base := seg
		if parentChain != "" {
			base = parentChain + "/" + seg
		}
		// §6.9 intra-file same-title disambiguation: suffix -2, -3, … on repeats,
		// incrementing until the candidate is not already occupied by a prior emitted
		// chain (whether naturally or auto-disambiguated). This prevents the case
		// where a natural slug (e.g. "overview-2" from title "Overview 2") occupies
		// the same slot that the auto-disambiguator would pick for a later "Overview".
		seenChainCount[base]++
		chain := base
		if n := seenChainCount[base]; n > 1 {
			// Start at the counter value and keep incrementing until we find a chain
			// not already emitted by a previous section in this file.
			candidate := n
			for {
				chain = base + "-" + itoa(candidate)
				if _, taken := emittedChains[chain]; !taken {
					break
				}
				candidate++
			}
		}
		emittedChains[chain] = struct{}{}

		startByte := max(0, min(s.StartByte, srcLen))
		endByte := max(startByte, min(s.EndByte, srcLen))
		region := src[startByte:endByte]
		id := fileRelPath + "#doc/" + chain

		res.nodes = append(res.nodes, ports.Node{
			Core: ports.NodeCore{
				ID:          id,
				ArtifactRef: ref,
				Version:     version,
				Kind:        "doc.Section",
				Content:     string(region),
				Language:    "", // structural ingest does not detect natural language; "" is the explicit unknown per NodeCore contract
				Position: &core.Position{
					StartByte: startByte,
					EndByte:   endByte,
				},
				FilePath:     filePath,
				RegionHash:   core.RegionHash(region),
				FileRawHash:  core.RawFileHash(src),
				FileNormHash: core.NormFileHash(src),
				CreatedAt:    now,
				UpdatedAt:    now,
			},
			DocExt: &ports.DocNodeExt{HeadingLevel: level},
		})

		res.edges = append(res.edges, ports.Edge{
			SourceNodeID:   parentID,
			TargetNodeID:   id,
			RelationKind:   relationDocContains,
			AlgoProvenance: algoProvenance,
			AlgoConfidence: 1.0,
			ArtifactRef:    ref,
			Version:        version,
			ConfidenceTier: ports.EXTRACTED,
		})

		stack = append(stack, openSection{level: level, chain: chain, id: id})
	}

	return res
}
