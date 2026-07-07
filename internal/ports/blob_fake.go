// Package ports — blob_fake.go provides FakeBlobStore, an in-memory
// content-addressed BlobStore for tests. It is NOT a behavioral mock: it
// implements the real content-addressed, lossless, deduplicating contract over
// an in-memory map (sha256 hex → bytes). Service-layer tests can store and
// retrieve real artifacts through it without touching a filesystem, and the
// dedup / not-found / integrity semantics match the production fs adapter.
//
// It lives in package ports (not ports_test) so consuming packages import it
// directly without a circular dependency, mirroring FakeStorage.
//
// Authoritative source: SPEC §6.6.6.
package ports

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"sync"
)

// FakeBlobStore is an in-memory, content-addressed BlobStore for tests. Stored
// bytes are keyed by their SHA-256 hex digest, so identical content dedups to a
// single entry — the same real lossless behavior the fs adapter provides. It is
// safe for concurrent use.
//
// Authoritative source: SPEC §6.6.6.
type FakeBlobStore struct {
	// mu guards blobs for concurrent access per §1.1.17.
	mu sync.Mutex

	// blobs maps a SHA-256 hex digest to a defensive copy of the stored bytes.
	blobs map[string][]byte
}

// NewFakeBlobStore returns a ready-to-use FakeBlobStore with an initialized
// backing map.
func NewFakeBlobStore() *FakeBlobStore {
	return &FakeBlobStore{blobs: make(map[string][]byte)}
}

// Compile-time assertion that *FakeBlobStore satisfies BlobStore.
var _ BlobStore = (*FakeBlobStore)(nil)

// PutTyped hashes data with SHA-256, stores a defensive copy under the hex
// digest (deduplicating on identical content), and returns a BlobRef. The ctx
// is accepted to satisfy the interface; the in-memory store does no I/O so it
// is not honored for cancellation.
func (f *FakeBlobStore) PutTyped(_ context.Context, data []byte, contentType string) (BlobRef, error) {
	sum := sha256.Sum256(data)
	h := hex.EncodeToString(sum[:])

	f.mu.Lock()
	if _, ok := f.blobs[h]; !ok {
		cp := make([]byte, len(data))
		copy(cp, data)
		f.blobs[h] = cp
	}
	f.mu.Unlock()

	return BlobRef{Hash: h, ContentType: contentType, ByteLen: int64(len(data))}, nil
}

// Get returns a defensive copy of the bytes referenced by ref. It returns
// ErrBlobNotFound when no blob exists for ref.Hash — never nil-with-empty-bytes
// on a miss. It enforces the same ByteLen integrity check the production
// fs.Store.Get performs: a length mismatch between the stored bytes and
// ref.ByteLen is surfaced as an explicit error (§6.6.6 integrity contract). The
// ctx is accepted to satisfy the interface.
func (f *FakeBlobStore) Get(_ context.Context, ref BlobRef) ([]byte, error) {
	f.mu.Lock()
	stored, ok := f.blobs[ref.Hash]
	f.mu.Unlock()
	if !ok {
		return nil, ErrBlobNotFound
	}
	if int64(len(stored)) != ref.ByteLen {
		return nil, fmt.Errorf("blob_fake: Get: length mismatch for hash %s: stored %d bytes, ref.ByteLen=%d", ref.Hash, len(stored), ref.ByteLen)
	}
	out := make([]byte, len(stored))
	copy(out, stored)
	return out, nil
}
