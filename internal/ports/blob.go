// Package ports — blob.go declares the content-addressed binary-artifact
// storage seam (SPEC §6.6.6 lossless foundation). A BlobStore owns the raw
// bytes of any binary artifact (an original PDF, a per-page rendered image,
// an OOXML container); the graph node carries only a BlobRef — never the bytes
// themselves. This keeps DGraph rows small and lets the binary substrate scale
// independently of the graph.
//
// Authoritative source: SPEC §6.6.6 (lossless + FE storage foundation).
package ports

import (
	"context"
	"errors"
	"fmt"
	"regexp"
)

// ErrBlobNotFound is returned by BlobStore.Get when the referenced blob is
// absent from the store. Per the fail-loud discipline a lookup miss is an
// explicit sentinel error, never a nil-with-empty-bytes return. Callers use
// errors.Is to detect it.
var ErrBlobNotFound = errors.New("blob not found")

// hexSHA256Pattern matches a lowercase hex-encoded SHA-256 digest: exactly 64
// characters drawn from [0-9a-f]. Used by BlobRef.Validate to reject malformed
// or uppercase hashes at the port boundary.
var hexSHA256Pattern = regexp.MustCompile(`^[0-9a-f]{64}$`)

// BlobRef is the content-addressed reference to a single binary artifact held
// in a BlobStore. It is the value that travels on a graph node
// (NodeCore.RawBlob, DocNodeExt.PageImage) — the node never carries the bytes,
// only this ref. Because Hash is the SHA-256 of the content, two identical
// artifacts collapse to one stored blob (lossless dedup), and a BlobRef is a
// stable, verifiable handle: Get can re-hash the bytes and confirm they match.
//
// Authoritative source: SPEC §6.6.6.
type BlobRef struct {
	// Hash is the lowercase hex-encoded SHA-256 digest of the artifact's
	// bytes (exactly 64 hex characters). It is the content address: the
	// BlobStore derives its storage path from this value, so two writes of
	// identical content produce identical Hashes and dedup to one blob.
	Hash string

	// ContentType is the MIME type of the artifact (e.g. "application/pdf",
	// "image/png"). It is metadata carried alongside the ref so consumers can
	// dispatch on type without re-sniffing the bytes. May be empty when the
	// type is unknown.
	ContentType string

	// ByteLen is the exact length in bytes of the stored artifact. Get uses
	// it as a fail-loud integrity gate: a read whose length does not match
	// ByteLen indicates corruption and is rejected rather than returned.
	// Must be >= 0.
	ByteLen int64
}

// Validate checks the BlobRef invariants a BlobStore implementation MUST enforce
// before trusting a ref. Per the SPEC §6.6.6 content-addressed contract:
//
//   - Hash must be a 64-character lowercase hex SHA-256 digest. An uppercase,
//     truncated, or non-hex value is rejected — the content address is the
//     trust anchor and a malformed one cannot be verified.
//   - ByteLen must be >= 0. A negative length is meaningless and would defeat
//     the Get integrity check.
//
// Validation failure is an explicit error — never silently coerced.
func (r BlobRef) Validate() error {
	if !hexSHA256Pattern.MatchString(r.Hash) {
		return fmt.Errorf("ports: BlobRef.Validate: Hash %q must be a 64-char lowercase hex sha256", r.Hash)
	}
	if r.ByteLen < 0 {
		return fmt.Errorf("ports: BlobRef.Validate: ByteLen %d must be >= 0", r.ByteLen)
	}
	return nil
}

// BlobStore is the hexagonal boundary between Hylla's ingest/enrichment layer
// and any content-addressed binary substrate (local filesystem, object store,
// etc.). It is lossless by construction: PutTyped stores the exact bytes under
// their content hash, and Get returns those exact bytes verified against the
// ref's ByteLen.
//
// All methods accept ctx context.Context as the first parameter per the
// concurrent-by-construction discipline (§1.1.17). The first concrete
// implementation is the filesystem adapter in internal/adapters/blob/fs.
//
// Authoritative source: SPEC §6.6.6.
type BlobStore interface {
	// PutTyped stores data under its SHA-256 content hash and returns a BlobRef
	// describing the stored artifact. It is idempotent and deduplicating: a
	// repeat Put of identical bytes returns the same Hash and does not rewrite
	// the blob. contentType is recorded on the returned ref. Implementations
	// MUST write content-addressed and lossless — the stored bytes equal the
	// input bytes exactly.
	PutTyped(ctx context.Context, data []byte, contentType string) (BlobRef, error)

	// Get returns the exact bytes referenced by ref. It verifies the returned
	// length against ref.ByteLen and fails loud on mismatch (corruption).
	// Returns ErrBlobNotFound when no blob exists for ref.Hash — never
	// nil-with-empty-bytes on a miss.
	Get(ctx context.Context, ref BlobRef) ([]byte, error)
}
