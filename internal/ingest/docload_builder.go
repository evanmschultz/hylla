package ingest

import (
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// BuildDocLoad is the pure transform at the heart of the LOSSLESS doc-loader
// path, mirroring BuildFile (code) and BuildDoc (text) for binary documents.
// Given the per-page decomposition a ports.DocLoader produced for one binary
// document (today a PDF), the document's raw bytes, the owning artifact ref,
// and the caller's version + timestamp, it returns one doc.Doc node, one
// doc.Page node per page, and the structural doc.contains edges connecting the
// doc to each of its pages.
//
// Unlike BuildDoc, the produced nodes are NOT byte-addressable: a PDF page is a
// rendered surface, not a contiguous byte region of the source file (SPEC
// §6.7.5). Every node therefore carries Position == nil and anchors its content
// through content-addressed BlobRefs instead:
//
//   - the doc.Doc node carries Core.RawBlob = &res.Raw (the lossless raw-bytes
//     anchor) so a consumer can re-fetch the exact ingested bytes;
//   - each doc.Page node carries DocExt.PageImage = &page.Image (the rendered
//     page PNG) and DocExt.PageIndex = page.Index, with the page's extracted
//     text in Core.Content.
//
// IDs follow the SPEC §6.9 hierarchical scheme: the doc node is
// "<file-rel>#doc" and each page is "<file-rel>#doc/page-<index>", so a doc and
// its pages never collide with the code (#file/#<kind>) or text-doc
// (#doc/<slug-chain>) ID spaces. file hashes (RawFileHash / NormFileHash /
// RegionHash) are computed over the raw source bytes so the runner's
// incremental-diff (file_path → FileRawHash) recognizes an unchanged PDF and
// skips re-loading it, exactly as for code and text files.
//
// Determinism: BuildDocLoad performs no I/O and reads no clock — version and
// now are caller-supplied, and the BlobRefs already carry their content hashes
// — so identical inputs yield identical outputs, keeping it table-testable in
// isolation from any loader or storage adapter. The returned nodes satisfy
// NodeCore.Validate's doc.* rules (DocExt set, the other *Ext pointers nil, a
// non-nil RawBlob that validates) and the edges satisfy Edge.Validate, so the
// runner writes them without further massaging.
//
// Authoritative source: SPEC §6.6.6 (lossless + FE storage), §6.7.5
// (non-byte-addressable nodes), §6.9 (hierarchical IDs).
func BuildDocLoad(
	fileRelPath string,
	filePath string,
	res ports.DocLoadResult,
	src []byte,
	ref core.ArtifactRef,
	version core.Version,
	now time.Time,
) buildResult {
	rawHash := core.RawFileHash(src)
	normHash := core.NormFileHash(src)
	regionHash := core.RegionHash(src)

	// Capture the raw blob ref by value into a fresh address: res may be reused
	// or mutated by the caller after this returns, so the node must own its ref.
	rawBlob := res.Raw

	docID := fileRelPath + "#doc"
	docNode := ports.Node{
		Core: ports.NodeCore{
			ID:          docID,
			ArtifactRef: ref,
			Version:     version,
			Kind:        "doc.Doc",
			// Content stays empty: the doc node's bytes live in RawBlob, not
			// inline (a binary PDF is not meaningful UTF-8 Content).
			Content:  "",
			Language: "", // structural ingest does not detect natural language; "" is the explicit unknown per NodeCore contract
			// Position nil: a binary document is non-byte-addressable per §6.7.5.
			Position:     nil,
			FilePath:     filePath,
			RawBlob:      &rawBlob,
			RegionHash:   regionHash,
			FileRawHash:  rawHash,
			FileNormHash: normHash,
			CreatedAt:    now,
			UpdatedAt:    now,
		},
		DocExt: &ports.DocNodeExt{HeadingLevel: 0},
	}

	res2 := buildResult{
		nodes: make([]ports.Node, 0, 1+len(res.Pages)),
		edges: make([]ports.Edge, 0, len(res.Pages)),
	}
	res2.nodes = append(res2.nodes, docNode)

	for _, page := range res.Pages {
		// Own the page-image ref by value (same reasoning as rawBlob above).
		pageImage := page.Image
		pageID := docID + "/page-" + itoa(page.Index)

		res2.nodes = append(res2.nodes, ports.Node{
			Core: ports.NodeCore{
				ID:          pageID,
				ArtifactRef: ref,
				Version:     version,
				Kind:        "doc.Page",
				Content:     page.Text,
				Language:    "", // structural ingest does not detect natural language; "" is the explicit unknown per NodeCore contract
				Position:    nil,
				FilePath:    filePath,
				// Page hashes mirror the parent doc's file hashes so the
				// incremental-diff treats the whole document as one unit: when
				// the source PDF's RawFileHash is unchanged, every page node it
				// produced is recognized as unchanged too.
				RegionHash:   regionHash,
				FileRawHash:  rawHash,
				FileNormHash: normHash,
				CreatedAt:    now,
				UpdatedAt:    now,
			},
			DocExt: &ports.DocNodeExt{
				HeadingLevel: 0,
				PageImage:    &pageImage,
				PageIndex:    page.Index,
			},
		})

		res2.edges = append(res2.edges, ports.Edge{
			SourceNodeID:   docID,
			TargetNodeID:   pageID,
			RelationKind:   relationDocContains,
			AlgoProvenance: algoProvenance,
			AlgoConfidence: 1.0,
			ArtifactRef:    ref,
			Version:        version,
			ConfidenceTier: ports.EXTRACTED,
		})
	}

	return res2
}
