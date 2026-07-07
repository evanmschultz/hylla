package pdfium_test

import (
	"bytes"
	"context"
	"image"
	_ "image/png"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/adapters/doc/pdfium"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestLoader_Load_RealPDF_LosslessDecomposition drives the real pdfium WASM
// runtime against a real on-disk PDF through a real content-addressed BlobStore
// (no behavioral mock). It asserts the SPEC §6.6.6 lossless contract end to end:
// the raw PDF round-trips byte-identical out of the store, every page yields a
// real decodable PNG image blob, and the text pages carry extracted text.
func TestLoader_Load_RealPDF_LosslessDecomposition(t *testing.T) {
	src, err := os.ReadFile(filepath.Join("testdata", "minimal.pdf"))
	if err != nil {
		t.Fatalf("read testdata pdf: %v", err)
	}
	if len(src) == 0 {
		t.Fatal("testdata pdf is empty")
	}

	store := ports.NewFakeBlobStore()
	loader, err := pdfium.New(store)
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	t.Cleanup(func() {
		if cerr := loader.Close(); cerr != nil {
			t.Errorf("Close: %v", cerr)
		}
	})

	ctx := context.Background()
	res, err := loader.Load(ctx, "minimal.pdf", src)
	if err != nil {
		t.Fatalf("Load: %v", err)
	}

	// --- Raw lossless anchor ---
	if err := res.Raw.Validate(); err != nil {
		t.Fatalf("Raw ref invalid: %v", err)
	}
	if res.Raw.ContentType != "application/pdf" {
		t.Errorf("Raw.ContentType = %q, want application/pdf", res.Raw.ContentType)
	}
	if res.Raw.ByteLen != int64(len(src)) {
		t.Errorf("Raw.ByteLen = %d, want %d", res.Raw.ByteLen, len(src))
	}
	rawBack, err := store.Get(ctx, res.Raw)
	if err != nil {
		t.Fatalf("Get raw blob: %v", err)
	}
	if !bytes.Equal(rawBack, src) {
		t.Error("raw blob bytes are NOT byte-identical to source (lossless violation)")
	}

	// --- Per-page decomposition ---
	const wantPages = 2
	if len(res.Pages) != wantPages {
		t.Fatalf("len(Pages) = %d, want %d", len(res.Pages), wantPages)
	}

	for i, page := range res.Pages {
		if page.Index != i {
			t.Errorf("page %d Index = %d, want %d", i, page.Index, i)
		}

		// Image ref valid + decodes as a real PNG out of the blob store.
		if err := page.Image.Validate(); err != nil {
			t.Errorf("page %d Image ref invalid: %v", i, err)
			continue
		}
		if page.Image.ContentType != "image/png" {
			t.Errorf("page %d Image.ContentType = %q, want image/png", i, page.Image.ContentType)
		}
		imgBytes, err := store.Get(ctx, page.Image)
		if err != nil {
			t.Errorf("page %d Get image blob: %v", i, err)
			continue
		}
		img, format, err := image.Decode(bytes.NewReader(imgBytes))
		if err != nil {
			t.Errorf("page %d image bytes do not decode: %v", i, err)
			continue
		}
		if format != "png" {
			t.Errorf("page %d decoded format = %q, want png", i, format)
		}
		if b := img.Bounds(); b.Dx() <= 0 || b.Dy() <= 0 {
			t.Errorf("page %d decoded image has empty bounds %v", i, b)
		}

		// Text was extracted for the text pages.
		if strings.TrimSpace(page.Text) == "" {
			t.Errorf("page %d Text is empty, want extracted text", i)
		}
	}

	// Spot-check the known text content survived extraction.
	if !strings.Contains(res.Pages[0].Text, "Hello") {
		t.Errorf("page 0 text %q missing expected substring 'Hello'", res.Pages[0].Text)
	}
}

// TestNew_NilBlobStore_Errors confirms the fail-loud guard: a Loader cannot be
// constructed without a BlobStore to hold its lossless output.
func TestNew_NilBlobStore_Errors(t *testing.T) {
	if _, err := pdfium.New(nil); err == nil {
		t.Fatal("New(nil) = nil error, want fail-loud error")
	}
}
