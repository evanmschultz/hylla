package ingest

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// rawHashHex / pageHashHex are valid 64-char lowercase hex SHA-256 digests so
// the BlobRefs they label pass ports.BlobRef.Validate (the NodeCore.Validate
// RawBlob / PageImage gate). They are arbitrary fixed values — BuildDocLoad is
// a pure transform that copies refs through without re-hashing.
const (
	rawHashHex   = "1111111111111111111111111111111111111111111111111111111111111111"
	page0HashHex = "2222222222222222222222222222222222222222222222222222222222222222"
	page1HashHex = "3333333333333333333333333333333333333333333333333333333333333333"
)

// docLoadFixture returns a realistic ports.DocLoadResult for a 2-page document:
// a raw application/pdf blob ref plus two pages, each with extracted text and a
// rendered image/png blob ref. This is a real value DTO (the exact shape the
// pdfium adapter returns), not a behavioral mock.
func docLoadFixture() ports.DocLoadResult {
	return ports.DocLoadResult{
		Raw: ports.BlobRef{Hash: rawHashHex, ContentType: "application/pdf", ByteLen: 875},
		Pages: []ports.DocPage{
			{Index: 0, Text: "page zero text", Image: ports.BlobRef{Hash: page0HashHex, ContentType: "image/png", ByteLen: 1024}},
			{Index: 1, Text: "page one text", Image: ports.BlobRef{Hash: page1HashHex, ContentType: "image/png", ByteLen: 2048}},
		},
	}
}

func TestBuildDocLoad_NodeCount_DocPlusOnePerPage(t *testing.T) {
	res := BuildDocLoad("docs/manual.pdf", "/abs/docs/manual.pdf", docLoadFixture(), []byte("%PDF-1.4 raw"), testRef, testVersion, docNow)
	// 1 doc.Doc + 2 doc.Page.
	if len(res.nodes) != 3 {
		t.Fatalf("nodes: got %d, want 3 (1 doc + 2 pages)", len(res.nodes))
	}
	if len(res.edges) != 2 {
		t.Fatalf("edges: got %d, want 2 (doc.contains per page)", len(res.edges))
	}
}

func TestBuildDocLoad_DocNode_KindRawBlobAndNilPosition(t *testing.T) {
	src := []byte("%PDF-1.4 raw bytes")
	res := BuildDocLoad("docs/manual.pdf", "/abs/docs/manual.pdf", docLoadFixture(), src, testRef, testVersion, docNow)

	doc := res.nodes[0]
	if doc.Core.Kind != "doc.Doc" {
		t.Errorf("doc node Kind: got %q, want doc.Doc", doc.Core.Kind)
	}
	if doc.Core.ID != "docs/manual.pdf#doc" {
		t.Errorf("doc node ID: got %q, want docs/manual.pdf#doc", doc.Core.ID)
	}
	if doc.Core.Position != nil {
		t.Errorf("doc node Position: got %+v, want nil (non-byte-addressable)", doc.Core.Position)
	}
	if doc.Core.RawBlob == nil {
		t.Fatalf("doc node RawBlob: got nil, want the raw blob ref")
	}
	if doc.Core.RawBlob.Hash != rawHashHex {
		t.Errorf("doc node RawBlob.Hash: got %q, want %q", doc.Core.RawBlob.Hash, rawHashHex)
	}
	if doc.DocExt == nil || doc.DocExt.HeadingLevel != 0 {
		t.Errorf("doc node DocExt: got %+v, want {HeadingLevel:0}", doc.DocExt)
	}
	// File hashes are computed over the raw src so the incremental-diff works.
	if doc.Core.FileRawHash != core.RawFileHash(src) {
		t.Errorf("doc node FileRawHash mismatch with raw src")
	}
}

func TestBuildDocLoad_PageNodes_CarryImageIndexAndText(t *testing.T) {
	res := BuildDocLoad("docs/manual.pdf", "/abs/docs/manual.pdf", docLoadFixture(), []byte("%PDF"), testRef, testVersion, docNow)

	pages := res.nodes[1:]
	if len(pages) != 2 {
		t.Fatalf("page nodes: got %d, want 2", len(pages))
	}
	wantHash := []string{page0HashHex, page1HashHex}
	wantText := []string{"page zero text", "page one text"}
	for i, p := range pages {
		if p.Core.Kind != "doc.Page" {
			t.Errorf("page %d Kind: got %q, want doc.Page", i, p.Core.Kind)
		}
		wantID := "docs/manual.pdf#doc/page-" + itoa(i)
		if p.Core.ID != wantID {
			t.Errorf("page %d ID: got %q, want %q", i, p.Core.ID, wantID)
		}
		if p.Core.Position != nil {
			t.Errorf("page %d Position: got %+v, want nil", i, p.Core.Position)
		}
		if p.Core.Content != wantText[i] {
			t.Errorf("page %d Content: got %q, want %q", i, p.Core.Content, wantText[i])
		}
		if p.DocExt == nil {
			t.Fatalf("page %d DocExt: got nil", i)
		}
		if p.DocExt.PageIndex != i {
			t.Errorf("page %d PageIndex: got %d, want %d", i, p.DocExt.PageIndex, i)
		}
		if p.DocExt.PageImage == nil || p.DocExt.PageImage.Hash != wantHash[i] {
			t.Errorf("page %d PageImage: got %+v, want hash %q", i, p.DocExt.PageImage, wantHash[i])
		}
	}
}

func TestBuildDocLoad_ContainsEdges_DocToEachPage(t *testing.T) {
	res := BuildDocLoad("docs/manual.pdf", "/abs/docs/manual.pdf", docLoadFixture(), []byte("%PDF"), testRef, testVersion, docNow)

	for i, e := range res.edges {
		if e.SourceNodeID != "docs/manual.pdf#doc" {
			t.Errorf("edge %d source: got %q, want the doc node", i, e.SourceNodeID)
		}
		wantTarget := "docs/manual.pdf#doc/page-" + itoa(i)
		if e.TargetNodeID != wantTarget {
			t.Errorf("edge %d target: got %q, want %q", i, e.TargetNodeID, wantTarget)
		}
		if e.RelationKind != relationDocContains {
			t.Errorf("edge %d relation: got %q, want %q", i, e.RelationKind, relationDocContains)
		}
		if e.ConfidenceTier != ports.EXTRACTED {
			t.Errorf("edge %d tier: got %v, want EXTRACTED", i, e.ConfidenceTier)
		}
	}
}

// TestBuildDocLoad_AllNodesValidate is the load-bearing assertion: every node
// BuildDocLoad emits must pass NodeCore.Validate's doc.* rules (DocExt set, the
// other *Ext pointers nil, a non-nil RawBlob that validates) and every edge
// must pass Edge.Validate, so the runner writes them without further massaging.
func TestBuildDocLoad_AllNodesValidate(t *testing.T) {
	res := BuildDocLoad("docs/manual.pdf", "/abs/docs/manual.pdf", docLoadFixture(), []byte("%PDF raw"), testRef, testVersion, docNow)

	for i := range res.nodes {
		if err := res.nodes[i].Core.Validate(&res.nodes[i]); err != nil {
			t.Errorf("node %d (%s) failed Validate: %v", i, res.nodes[i].Core.ID, err)
		}
	}
	for i := range res.edges {
		if err := res.edges[i].Validate(); err != nil {
			t.Errorf("edge %d failed Validate: %v", i, err)
		}
	}
}

// TestBuildDocLoad_NoPages_DocNodeOnly covers a binary format with no page
// concept (or an empty document): exactly one doc.Doc node, no pages, no edges.
func TestBuildDocLoad_NoPages_DocNodeOnly(t *testing.T) {
	res := BuildDocLoad("docs/empty.pdf", "/abs/docs/empty.pdf", ports.DocLoadResult{
		Raw: ports.BlobRef{Hash: rawHashHex, ContentType: "application/pdf", ByteLen: 1},
	}, []byte("x"), testRef, testVersion, docNow)

	if len(res.nodes) != 1 || res.nodes[0].Core.Kind != "doc.Doc" {
		t.Fatalf("nodes: got %d, want 1 doc.Doc node", len(res.nodes))
	}
	if len(res.edges) != 0 {
		t.Errorf("edges: got %d, want 0", len(res.edges))
	}
}
