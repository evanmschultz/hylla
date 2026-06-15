//go:build integration

// Package ingest_test — docload_integration_test.go exercises the LOSSLESS
// doc-loader path end-to-end against the REAL pdfium WebAssembly loader, a real
// filesystem-backed BlobStore, and a live DGraph standalone container. It wires
// the production adapters exactly as `hylla ingest` does — fs.NewStore +
// pdfium.New + ingest.WithDocLoader — over a temp repo containing a real PDF,
// then reads the graph back to assert a doc.Doc node plus one doc.Page node per
// page persisted with their blob refs surviving the round-trip (SPEC §6.6.6).
//
// It shares the package-level TestMain / sharedDgraphEndpoint / newAdapter /
// requireIntegration harness defined in integration_test.go (same ingest_test
// package), so it spins up no container of its own. The `integration` build tag
// keeps it out of the default `mage check`; it runs only under `mage integration`.
package ingest_test

import (
	"context"
	"os"
	"path/filepath"
	"runtime"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/adapters/blob/fs"
	"github.com/evanmschultz/hylla/internal/adapters/doc/pdfium"
	bageparser "github.com/evanmschultz/hylla/internal/adapters/parser/bage"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ingest"
	"github.com/evanmschultz/hylla/internal/ports"
)

// minimalPDFBytes reads the real 875-byte minimal.pdf fixture shipped with the
// pdfium adapter, locating it relative to THIS source file via runtime.Caller
// so the lookup is independent of the test's working directory. Reusing the
// existing fixture (rather than copying a binary into ingest/testdata) keeps a
// single source of truth for the PDF bytes.
func minimalPDFBytes(t *testing.T) []byte {
	t.Helper()
	_, thisFile, _, ok := runtime.Caller(0)
	if !ok {
		t.Fatal("runtime.Caller(0) failed; cannot locate testdata PDF")
	}
	dir := filepath.Dir(thisFile)
	pdfPath := filepath.Join(dir, "..", "adapters", "doc", "pdfium", "testdata", "minimal.pdf")
	src, err := os.ReadFile(pdfPath)
	if err != nil {
		t.Fatalf("read fixture pdf %q: %v", pdfPath, err)
	}
	if len(src) == 0 {
		t.Fatalf("fixture pdf %q is empty", pdfPath)
	}
	return src
}

// TestIntegration_Ingest_PdfThroughDocLoader ingests a temp repo containing one
// real PDF through the production loader chain and asserts the persisted graph
// carries a doc.Doc node (with a raw blob ref) plus >= 1 doc.Page node (each
// with a PageImage ref), all surviving the DGraph round-trip.
func TestIntegration_Ingest_PdfThroughDocLoader(t *testing.T) {
	requireIntegration(t)

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	adapter := newAdapter(ctx, t, sharedDgraphEndpoint)

	// Lay down a temp repo with one real PDF.
	root := t.TempDir()
	pdfPath := filepath.Join(root, "docs", "manual.pdf")
	if err := os.MkdirAll(filepath.Dir(pdfPath), 0o755); err != nil {
		t.Fatalf("mkdir: %v", err)
	}
	if err := os.WriteFile(pdfPath, minimalPDFBytes(t), 0o644); err != nil {
		t.Fatalf("write pdf: %v", err)
	}

	// Production loader chain: filesystem blob store + pdfium loader.
	blobStore, err := fs.NewStore(filepath.Join(t.TempDir(), "blobs"))
	if err != nil {
		t.Fatalf("new blob store: %v", err)
	}
	loader, err := pdfium.New(blobStore)
	if err != nil {
		t.Fatalf("new pdfium loader: %v", err)
	}
	t.Cleanup(func() {
		if cerr := loader.Close(); cerr != nil {
			t.Logf("loader close: %v", cerr)
		}
	})

	ref := core.ArtifactRef{ArtifactID: "github.com/example/docload-fixture", Branch: "main"}
	runner := ingest.NewRunner(bageparser.NewParser(), adapter, ingest.WithDocLoader(loader))
	if err := runner.Ingest(ctx, root, ref, 1); err != nil {
		t.Fatalf("Ingest: %v", err)
	}

	rows, err := adapter.QueryNodes(ctx, ports.NodeQuery{ArtifactRef: ref})
	if err != nil {
		t.Fatalf("QueryNodes: %v", err)
	}

	var docDocs, docPages int
	for _, n := range rows {
		if n.Core.ArtifactRef != ref {
			t.Fatalf("cross-scope bleed: node %q has ref %v, want %v", n.Core.ID, n.Core.ArtifactRef, ref)
		}
		switch n.Core.Kind {
		case "doc.Doc":
			docDocs++
			if n.Core.RawBlob == nil || n.Core.RawBlob.Hash == "" {
				t.Errorf("doc.Doc node %q lost its raw blob ref across round-trip; got %+v", n.Core.ID, n.Core.RawBlob)
			}
		case "doc.Page":
			docPages++
			if n.DocExt == nil || n.DocExt.PageImage == nil || n.DocExt.PageImage.Hash == "" {
				t.Errorf("doc.Page node %q lost its PageImage ref across round-trip; got %+v", n.Core.ID, n.DocExt)
			}
		}
	}

	if docDocs != 1 {
		t.Errorf("doc.Doc nodes: got %d, want 1", docDocs)
	}
	if docPages < 1 {
		t.Errorf("doc.Page nodes: got %d, want >= 1", docPages)
	}
	t.Logf("pdf ingest round-trip: %d doc.Doc, %d doc.Page nodes persisted", docDocs, docPages)
}
