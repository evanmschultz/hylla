// Package pdfium implements ports.DocLoader over the klippa-app/go-pdfium
// WebAssembly build (no CGO). It is the LOSSLESS document loader of SPEC §6.6.6:
// Load stores the original PDF bytes verbatim in a BlobStore (the lossless
// anchor) and decomposes the document page-by-page into extracted text plus a
// rendered PNG image, each image likewise held in the BlobStore by content hash.
//
// The adapter owns a single-instance pdfium WebAssembly pool created once at
// construction (Init is comparatively expensive) and reused across every Load.
// Each Load borrows one instance from the pool, opens the document, renders, and
// returns the instance + document to the pool deterministically via defer — no
// WASM resource is leaked across calls. Callers MUST Close the Loader when done
// to tear the pool down.
//
// Authoritative source: SPEC §6.6.6.
package pdfium

import (
	"bytes"
	"context"
	"fmt"
	"image/png"
	"time"

	pdfium "github.com/klippa-app/go-pdfium"
	"github.com/klippa-app/go-pdfium/references"
	"github.com/klippa-app/go-pdfium/requests"
	"github.com/klippa-app/go-pdfium/webassembly"

	"github.com/evanmschultz/hylla/internal/ports"
)

// defaultDPI is the render resolution used when no WithDPI option is supplied.
// 150 DPI is a balance between legible page images and blob size; it is high
// enough to preserve fine text/diagram detail without exploding the PNG.
const defaultDPI = 150

// instanceTimeout bounds how long a Load waits to borrow a pdfium instance from
// the single-instance pool. With MaxTotal=1 a concurrent Load queues behind the
// active one; this timeout fails loud rather than blocking forever.
const instanceTimeout = 30 * time.Second

// Loader is a ports.DocLoader backed by the pdfium WebAssembly runtime. It holds
// a content-addressed BlobStore (where raw bytes + rendered page PNGs land) and
// a single-instance pdfium pool created once in New and reused per Load.
//
// Authoritative source: SPEC §6.6.6.
type Loader struct {
	// blob is the content-addressed substrate that stores the lossless raw PDF
	// bytes and each page's rendered PNG. The Loader never holds bytes itself —
	// it Puts and returns refs.
	blob ports.BlobStore

	// pool is the pdfium WebAssembly instance pool, initialized once in New. A
	// single instance (MinIdle/MaxIdle/MaxTotal = 1) is borrowed per Load.
	pool pdfium.Pool

	// dpi is the render resolution for page images, defaulting to defaultDPI.
	dpi int
}

// Option configures a Loader during construction. Options follow the functional
// options pattern so the common case (New(blob)) stays terse while render
// settings remain extensible without a widening constructor signature.
type Option func(*Loader)

// WithDPI sets the render resolution for page images. A non-positive value is
// ignored (the default is retained) so a caller cannot accidentally request a
// zero-DPI render.
func WithDPI(dpi int) Option {
	return func(l *Loader) {
		if dpi > 0 {
			l.dpi = dpi
		}
	}
}

// Compile-time assertion that *Loader satisfies ports.DocLoader.
var _ ports.DocLoader = (*Loader)(nil)

// New constructs a Loader holding the given BlobStore and a freshly initialized
// single-instance pdfium WebAssembly pool. Pool initialization is performed once
// here (it is the expensive step) and reused across every Load. A nil BlobStore
// is rejected fail-loud — the Loader cannot store its lossless output without
// one. The caller MUST Close the returned Loader to release the pool.
//
// Authoritative source: SPEC §6.6.6.
func New(blob ports.BlobStore, opts ...Option) (*Loader, error) {
	if blob == nil {
		return nil, fmt.Errorf("pdfium: New: blob store must not be nil")
	}

	l := &Loader{blob: blob, dpi: defaultDPI}
	for _, opt := range opts {
		opt(l)
	}

	pool, err := webassembly.Init(webassembly.Config{
		MinIdle:  1,
		MaxIdle:  1,
		MaxTotal: 1,
	})
	if err != nil {
		return nil, fmt.Errorf("pdfium: New: init webassembly pool: %w", err)
	}
	l.pool = pool

	return l, nil
}

// Close tears down the pdfium WebAssembly pool, releasing any unclosed instances
// and (for the single-threaded WASM build) unloading the library. It is
// idempotent-safe to the extent the underlying pool is; callers should call it
// exactly once when the Loader is no longer needed.
func (l *Loader) Close() error {
	if l.pool == nil {
		return nil
	}
	if err := l.pool.Close(); err != nil {
		return fmt.Errorf("pdfium: Close: close pool: %w", err)
	}
	l.pool = nil
	return nil
}

// Load decomposes the PDF carried in src into a lossless DocLoadResult. It (a)
// stores src verbatim under "application/pdf" as the Raw anchor; (b) borrows a
// pdfium instance, opens the document, and reads its page count; (c) for each
// page renders a PNG at the configured DPI (stored under "image/png") and
// extracts the page text; (d) returns the raw ref plus the ordered per-page
// decomposition. Every pdfium, blob, and PNG-encode failure is wrapped and
// returned fail-loud — a partial result is never returned. The borrowed instance
// and opened document are released deterministically via defer so no WASM
// resource leaks across calls. path is accepted for the port contract / logging
// and is not otherwise consulted (dispatch is on src bytes).
//
// Authoritative source: SPEC §6.6.6.
func (l *Loader) Load(ctx context.Context, path string, src []byte) (ports.DocLoadResult, error) {
	if l.pool == nil {
		return ports.DocLoadResult{}, fmt.Errorf("pdfium: Load: loader is closed")
	}

	raw, err := l.blob.PutTyped(ctx, src, "application/pdf")
	if err != nil {
		return ports.DocLoadResult{}, fmt.Errorf("pdfium: Load: store raw bytes for %q: %w", path, err)
	}

	inst, err := l.pool.GetInstance(instanceTimeout)
	if err != nil {
		return ports.DocLoadResult{}, fmt.Errorf("pdfium: Load: get pdfium instance for %q: %w", path, err)
	}
	defer inst.Close()

	data := src
	openRes, err := inst.OpenDocument(&requests.OpenDocument{File: &data})
	if err != nil {
		return ports.DocLoadResult{}, fmt.Errorf("pdfium: Load: open document %q: %w", path, err)
	}
	doc := openRes.Document
	defer inst.FPDF_CloseDocument(&requests.FPDF_CloseDocument{Document: doc})

	countRes, err := inst.FPDF_GetPageCount(&requests.FPDF_GetPageCount{Document: doc})
	if err != nil {
		return ports.DocLoadResult{}, fmt.Errorf("pdfium: Load: get page count for %q: %w", path, err)
	}

	pages := make([]ports.DocPage, 0, countRes.PageCount)
	for i := 0; i < countRes.PageCount; i++ {
		image, err := l.renderPagePNG(inst, doc, i)
		if err != nil {
			return ports.DocLoadResult{}, fmt.Errorf("pdfium: Load: render page %d of %q: %w", i, path, err)
		}

		imgRef, err := l.blob.PutTyped(ctx, image, "image/png")
		if err != nil {
			return ports.DocLoadResult{}, fmt.Errorf("pdfium: Load: store page %d image of %q: %w", i, path, err)
		}

		textRes, err := inst.GetPageText(&requests.GetPageText{
			Page: requests.Page{ByIndex: &requests.PageByIndex{Document: doc, Index: i}},
		})
		if err != nil {
			return ports.DocLoadResult{}, fmt.Errorf("pdfium: Load: extract text of page %d of %q: %w", i, path, err)
		}

		pages = append(pages, ports.DocPage{
			Index: i,
			Text:  textRes.Text,
			Image: imgRef,
		})
	}

	return ports.DocLoadResult{Raw: raw, Pages: pages}, nil
}

// renderPagePNG renders page index i of doc at the Loader's configured DPI and
// returns its PNG-encoded bytes. The pdfium WASM build allocates image resources
// that MUST be released via the response CleanupFunc — this is done via defer
// before the PNG bytes are returned, so no render buffer leaks. A nil rendered
// image is rejected fail-loud.
func (l *Loader) renderPagePNG(inst pdfium.Pdfium, doc references.FPDF_DOCUMENT, i int) ([]byte, error) {
	renderRes, err := inst.RenderPageInDPI(&requests.RenderPageInDPI{
		Page: requests.Page{ByIndex: &requests.PageByIndex{Document: doc, Index: i}},
		DPI:  l.dpi,
	})
	if err != nil {
		return nil, fmt.Errorf("render in dpi: %w", err)
	}
	defer renderRes.Cleanup()

	if renderRes.Result.Image == nil {
		return nil, fmt.Errorf("render produced a nil image")
	}

	var buf bytes.Buffer
	if err := png.Encode(&buf, renderRes.Result.Image); err != nil {
		return nil, fmt.Errorf("png encode: %w", err)
	}
	return buf.Bytes(), nil
}
