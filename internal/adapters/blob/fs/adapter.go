// Package fs implements ports.BlobStore over a local filesystem directory using
// a content-addressed, write-once, sharded layout. It is the lossless binary
// substrate behind the rebuild's document/image storage (SPEC §6.6.6): the
// graph node carries only a BlobRef; the bytes live here on disk under their
// SHA-256 hash.
//
// Layout: root/<h[0:2]>/<h[2:4]>/<h>, where h is the lowercase hex SHA-256 of
// the content. The two-level fan-out keeps any single directory from holding an
// unbounded number of entries. Writes are atomic (temp file + os.Rename) and
// write-once (an existing blob is never rewritten — identical content dedups to
// one file).
//
// Authoritative source: SPEC §6.6.6.
package fs

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"

	"github.com/evanmschultz/hylla/internal/ports"
)

// Store is a filesystem-backed ports.BlobStore rooted at a single directory.
// Callers typically pass ".hylla/blobs" as the root. The store creates the
// sharded subdirectories lazily on Put.
//
// Authoritative source: SPEC §6.6.6.
type Store struct {
	// root is the base directory under which content-addressed blobs are
	// stored in the <root>/<h[0:2]>/<h[2:4]>/<h> sharded layout.
	root string
}

// NewStore returns a Store rooted at the given directory. The directory is
// created (including parents) if it does not exist; a failure to create it is
// returned fail-loud rather than deferred to the first Put.
func NewStore(root string) (*Store, error) {
	if root == "" {
		return nil, fmt.Errorf("fs: NewStore: root must be non-empty")
	}
	if err := os.MkdirAll(root, 0o755); err != nil {
		return nil, fmt.Errorf("fs: NewStore: mkdir root %q: %w", root, err)
	}
	return &Store{root: root}, nil
}

// Compile-time assertion that *Store satisfies ports.BlobStore.
var _ ports.BlobStore = (*Store)(nil)

// blobPath returns the sharded on-disk path for a content hash:
// <root>/<h[0:2]>/<h[2:4]>/<h>. The caller guarantees h is a 64-char hex digest.
func (s *Store) blobPath(h string) string {
	return filepath.Join(s.root, h[0:2], h[2:4], h)
}

// PutTyped writes data under its SHA-256 content hash and returns a BlobRef.
// The write is ATOMIC (temp file in the destination's shard dir + os.Rename)
// and WRITE-ONCE: if the blob already exists the bytes are not rewritten, so
// identical content dedups to a single file and a concurrent or repeat Put is
// idempotent. The ctx is accepted to satisfy the interface; the local write is
// fast and not cancellation-checkpointed mid-flight.
func (s *Store) PutTyped(_ context.Context, data []byte, contentType string) (ports.BlobRef, error) {
	sum := sha256.Sum256(data)
	h := hex.EncodeToString(sum[:])
	ref := ports.BlobRef{Hash: h, ContentType: contentType, ByteLen: int64(len(data))}

	dst := s.blobPath(h)
	if _, err := os.Stat(dst); err == nil {
		// Blob already present — write-once dedup. Nothing to do.
		return ref, nil
	} else if !os.IsNotExist(err) {
		return ports.BlobRef{}, fmt.Errorf("fs: PutTyped: stat %q: %w", dst, err)
	}

	shardDir := filepath.Dir(dst)
	if err := os.MkdirAll(shardDir, 0o755); err != nil {
		return ports.BlobRef{}, fmt.Errorf("fs: PutTyped: mkdir shard %q: %w", shardDir, err)
	}

	// Write to a temp file in the SAME shard dir so os.Rename is an atomic
	// same-filesystem move rather than a cross-device copy.
	tmp, err := os.CreateTemp(shardDir, "blob-*.tmp")
	if err != nil {
		return ports.BlobRef{}, fmt.Errorf("fs: PutTyped: create temp: %w", err)
	}
	tmpName := tmp.Name()
	// Best-effort cleanup if we bail before the rename succeeds.
	defer func() { _ = os.Remove(tmpName) }()

	if _, err := tmp.Write(data); err != nil {
		_ = tmp.Close()
		return ports.BlobRef{}, fmt.Errorf("fs: PutTyped: write temp: %w", err)
	}
	if err := tmp.Close(); err != nil {
		return ports.BlobRef{}, fmt.Errorf("fs: PutTyped: close temp: %w", err)
	}

	if err := os.Rename(tmpName, dst); err != nil {
		// A racing writer may have created dst between our Stat and Rename.
		// Treat an existing destination as success (write-once dedup) rather
		// than an error.
		if _, statErr := os.Stat(dst); statErr == nil {
			return ref, nil
		}
		return ports.BlobRef{}, fmt.Errorf("fs: PutTyped: rename temp to %q: %w", dst, err)
	}
	return ref, nil
}

// Get reads the bytes referenced by ref from disk and verifies their length
// against ref.ByteLen, failing loud on mismatch (corruption). It returns
// ports.ErrBlobNotFound when no blob exists for ref.Hash — never
// nil-with-empty-bytes on a miss. The ctx is accepted to satisfy the interface.
func (s *Store) Get(_ context.Context, ref ports.BlobRef) ([]byte, error) {
	dst := s.blobPath(ref.Hash)
	data, err := os.ReadFile(dst)
	if err != nil {
		if os.IsNotExist(err) {
			return nil, ports.ErrBlobNotFound
		}
		return nil, fmt.Errorf("fs: Get: read %q: %w", dst, err)
	}
	if int64(len(data)) != ref.ByteLen {
		return nil, fmt.Errorf(
			"fs: Get: length mismatch for %s: on-disk %d != ref.ByteLen %d",
			ref.Hash, len(data), ref.ByteLen,
		)
	}
	return data, nil
}
