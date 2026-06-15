// Package fs_test exercises the filesystem BlobStore adapter against a REAL
// filesystem via t.TempDir() (no mocks) per the testcontainers/real-data
// discipline. Covers the content-addressed round-trip, dedup on identical
// content, the sharded write-once layout, the not-found sentinel, and the
// length-mismatch integrity gate.
package fs_test

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"os"
	"path/filepath"
	"testing"

	blobfs "github.com/evanmschultz/hylla/internal/adapters/blob/fs"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestStore_PutGet_RoundTrip_ReturnsExactBytes asserts that bytes written via
// PutTyped are returned verbatim by Get, with a content-addressed ref whose
// Hash, ContentType, and ByteLen describe the stored artifact.
func TestStore_PutGet_RoundTrip_ReturnsExactBytes(t *testing.T) {
	ctx := context.Background()
	store, err := blobfs.NewStore(t.TempDir())
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}

	data := []byte("the quick brown fox jumps over the lazy dog")
	ref, err := store.PutTyped(ctx, data, "text/plain")
	if err != nil {
		t.Fatalf("PutTyped: %v", err)
	}

	sum := sha256.Sum256(data)
	wantHash := hex.EncodeToString(sum[:])
	if ref.Hash != wantHash {
		t.Fatalf("ref.Hash = %q, want %q", ref.Hash, wantHash)
	}
	if ref.ContentType != "text/plain" {
		t.Fatalf("ref.ContentType = %q, want %q", ref.ContentType, "text/plain")
	}
	if ref.ByteLen != int64(len(data)) {
		t.Fatalf("ref.ByteLen = %d, want %d", ref.ByteLen, len(data))
	}
	if err := ref.Validate(); err != nil {
		t.Fatalf("ref.Validate: %v", err)
	}

	got, err := store.Get(ctx, ref)
	if err != nil {
		t.Fatalf("Get: %v", err)
	}
	if string(got) != string(data) {
		t.Fatalf("Get returned %q, want %q", got, data)
	}
}

// TestStore_PutTyped_Dedup_SameContentOneFile asserts that two writes of
// identical content produce the same Hash and leave exactly one blob file on
// disk (write-once content-addressed dedup).
func TestStore_PutTyped_Dedup_SameContentOneFile(t *testing.T) {
	ctx := context.Background()
	root := t.TempDir()
	store, err := blobfs.NewStore(root)
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}

	data := []byte("dedup me")
	ref1, err := store.PutTyped(ctx, data, "application/octet-stream")
	if err != nil {
		t.Fatalf("PutTyped #1: %v", err)
	}
	ref2, err := store.PutTyped(ctx, data, "application/octet-stream")
	if err != nil {
		t.Fatalf("PutTyped #2: %v", err)
	}
	if ref1.Hash != ref2.Hash {
		t.Fatalf("dedup: hashes differ: %q != %q", ref1.Hash, ref2.Hash)
	}

	// Exactly one regular file (the blob) should exist under root.
	count := 0
	var blobPath string
	err = filepath.WalkDir(root, func(path string, d os.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if !d.IsDir() {
			count++
			blobPath = path
		}
		return nil
	})
	if err != nil {
		t.Fatalf("WalkDir: %v", err)
	}
	if count != 1 {
		t.Fatalf("dedup: got %d files under root, want 1", count)
	}

	// Verify the sharded layout: <root>/<h[0:2]>/<h[2:4]>/<h>.
	h := ref1.Hash
	wantPath := filepath.Join(root, h[0:2], h[2:4], h)
	if blobPath != wantPath {
		t.Fatalf("sharded path = %q, want %q", blobPath, wantPath)
	}
}

// TestStore_Get_MissingBlob_ReturnsErrBlobNotFound asserts the fail-loud
// not-found sentinel: Get on a never-stored ref returns ports.ErrBlobNotFound,
// detectable via errors.Is, never nil-with-empty-bytes.
func TestStore_Get_MissingBlob_ReturnsErrBlobNotFound(t *testing.T) {
	ctx := context.Background()
	store, err := blobfs.NewStore(t.TempDir())
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}

	// A valid-shaped but never-stored hash.
	sum := sha256.Sum256([]byte("never stored"))
	ref := ports.BlobRef{Hash: hex.EncodeToString(sum[:]), ByteLen: 12}

	got, err := store.Get(ctx, ref)
	if !errors.Is(err, ports.ErrBlobNotFound) {
		t.Fatalf("Get miss: err = %v, want errors.Is(ErrBlobNotFound)", err)
	}
	if got != nil {
		t.Fatalf("Get miss: got %d bytes, want nil", len(got))
	}
}

// TestStore_Get_LengthMismatch_FailsLoud asserts the integrity gate: when the
// on-disk byte length does not match ref.ByteLen, Get fails loud rather than
// returning corrupt bytes. The stored blob is real; the ref's ByteLen is wrong.
func TestStore_Get_LengthMismatch_FailsLoud(t *testing.T) {
	ctx := context.Background()
	store, err := blobfs.NewStore(t.TempDir())
	if err != nil {
		t.Fatalf("NewStore: %v", err)
	}

	data := []byte("real bytes")
	ref, err := store.PutTyped(ctx, data, "text/plain")
	if err != nil {
		t.Fatalf("PutTyped: %v", err)
	}

	// Corrupt the ref's ByteLen so it disagrees with the stored bytes.
	bad := ref
	bad.ByteLen = ref.ByteLen + 7

	if _, err := store.Get(ctx, bad); err == nil {
		t.Fatalf("Get with mismatched ByteLen: got nil error, want length-mismatch failure")
	} else if errors.Is(err, ports.ErrBlobNotFound) {
		t.Fatalf("Get mismatch: got ErrBlobNotFound, want a length-mismatch error")
	}
}

// TestNewStore_EmptyRoot_FailsLoud asserts NewStore rejects an empty root
// rather than silently rooting the store at the current directory.
func TestNewStore_EmptyRoot_FailsLoud(t *testing.T) {
	if _, err := blobfs.NewStore(""); err == nil {
		t.Fatalf("NewStore(\"\"): got nil error, want non-empty-root failure")
	}
}
