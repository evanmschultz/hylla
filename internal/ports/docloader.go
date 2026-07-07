// Package ports — docloader.go declares the DocLoader seam: the boundary
// between Hylla's ingest pipeline and any format-specific document loader (the
// pdfium adapter landing in a later wave) that turns a binary document into its
// lossless raw blob plus a per-page text + image decomposition.
//
// This file ships the SEAM ONLY — there is no consumer yet. The pdfium adapter
// and the ingest wiring that calls DocLoader.Load arrive in a later wave; this
// declares the contract those parts will satisfy and call, per the smallest-
// concrete-design discipline (declare the port where its first real consumer
// will need it, no speculative method surface beyond Load).
//
// Authoritative source: SPEC §6.6.6 (lossless + FE storage foundation).
package ports

import "context"

// DocPage is one page of a decomposed document: its zero-based index, the
// extracted text for that page, and a BlobRef to the rendered page image held
// in a BlobStore. The image bytes live in the blob store; this struct carries
// only the ref so a page round-trips losslessly without inlining binary data.
//
// Authoritative source: SPEC §6.6.6.
type DocPage struct {
	// Index is the zero-based page number within the source document.
	Index int

	// Text is the extracted text content of this page. May be empty for a
	// page that is image-only.
	Text string

	// Image is the content-addressed reference to this page's rendered image
	// in a BlobStore. Its zero value (empty Hash) signals "no page image".
	Image BlobRef
}

// DocLoadResult is the output of loading one binary document: a BlobRef to the
// original, unmodified source bytes (the lossless anchor) plus the ordered
// per-page decomposition.
//
// Authoritative source: SPEC §6.6.6.
type DocLoadResult struct {
	// Raw is the content-addressed reference to the original source bytes of
	// the document, stored losslessly in a BlobStore. It is the anchor that
	// lets a consumer re-fetch the exact bytes that were ingested.
	Raw BlobRef

	// Pages is the ordered per-page decomposition of the document. Empty for a
	// format with no page concept.
	Pages []DocPage
}

// DocLoader is the provider-agnostic seam between the ingest pipeline and a
// format-specific document loader (e.g. a pdfium-backed PDF loader). Load
// receives the document's path (for type dispatch / logging) and its raw bytes,
// and returns the lossless raw blob plus the per-page text + image
// decomposition. The implementation owns storing bytes into the BlobStore and
// returning the resulting refs.
//
// Authoritative source: SPEC §6.6.6.
type DocLoader interface {
	// Load decomposes the document at path (carrying its raw bytes in src) into
	// a DocLoadResult: a lossless raw blob ref plus the ordered per-page text +
	// image refs. The ctx is honored for cancellation per §1.1.17. A non-nil
	// error means the document could not be loaded; partial results are never
	// silently returned.
	Load(ctx context.Context, path string, src []byte) (DocLoadResult, error)
}
