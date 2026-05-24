//go:build integration

// Package dgraph_test — artifact_read_integration_test.go exercises ReadArtifact
// and the artifact.Service facade against a live DGraph standalone container.
//
// This file shares the package dgraph_test declared in integration_test.go and
// reuses its helpers (requireIntegration, startDgraphContainer, newAdapter,
// sampleNode) directly — both files compile under the integration build tag and
// their package-level declarations are visible to each other at link time.
//
// Coverage (per droplet_16_4 acceptance criteria A1-A6):
//
//   - A2: UpsertArtifact + ReadArtifact round-trip verifies all four
//     ports.ArtifactMeta fields (SourceURL, IngestTimestamp, ContentHash,
//     Description) are stored and retrieved accurately.
//   - A3: A read for an absent artifact ref returns an error satisfying
//     errors.Is(err, ports.ErrArtifactNotFound).
//   - A4: Scope isolation — write artifact A only; reading artifact B must miss.
//   - A5: Concurrent ReadArtifact calls are issued via 8 raw goroutines +
//     sync.WaitGroup against a single shared adapter to exercise the
//     goroutine-safety of the dgo client pool under -race.
//   - A6: One end-to-end smoke path wires the live *Adapter through
//     artifact.New(storage).Get so the service facade is proven against real
//     DGraph without a separate service-package integration harness.
//
// Authoritative source: SPEC §2.10 StoragePort.ReadArtifact; §3.1.1 ArtifactRef
// foundation key; droplet_16_4 acceptance criteria A1-A6.
package dgraph_test

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/artifact"
)

// TestIntegration_ReadArtifact_RoundTrip covers AC A2: UpsertArtifact followed
// by ReadArtifact must return the same ports.ArtifactMeta fields that were
// stored. All four fields (SourceURL, IngestTimestamp, ContentHash, Description)
// are asserted. IngestTimestamp comparison truncates to 1-second precision
// because UpsertArtifact serialises the timestamp as RFC3339 (no sub-second
// resolution) before DGraph persists it.
func TestIntegration_ReadArtifact_RoundTrip(t *testing.T) {
	requireIntegration(t)
	t.Parallel()

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := startDgraphContainer(ctx, t)
	a := newAdapter(ctx, t, endpoint)

	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/artifact-read-roundtrip",
		Branch:     "main",
	}

	// Seed timestamp at 1-second granularity to survive RFC3339 round-trip.
	now := time.Now().UTC().Truncate(time.Second)
	want := ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/artifact-read-roundtrip",
		IngestTimestamp: now,
		ContentHash:     "sha256:cafebabe",
		Description:     "round-trip integration test artifact",
	}

	if err := a.UpsertArtifact(ctx, ref, want); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	got, err := a.ReadArtifact(ctx, ref)
	if err != nil {
		t.Fatalf("ReadArtifact: %v", err)
	}

	// ── field-by-field assertions ─────────────────────────────────────────────
	if got.SourceURL != want.SourceURL {
		t.Errorf("SourceURL: got %q, want %q", got.SourceURL, want.SourceURL)
	}
	if got.ContentHash != want.ContentHash {
		t.Errorf("ContentHash: got %q, want %q", got.ContentHash, want.ContentHash)
	}
	if got.Description != want.Description {
		t.Errorf("Description: got %q, want %q", got.Description, want.Description)
	}
	// IngestTimestamp: compare at 1-second precision due to RFC3339 serialisation.
	wantTS := want.IngestTimestamp.Truncate(time.Second)
	gotTS := got.IngestTimestamp.UTC().Truncate(time.Second)
	if !gotTS.Equal(wantTS) {
		t.Errorf("IngestTimestamp: got %v, want %v", gotTS, wantTS)
	}
}

// TestIntegration_ReadArtifact_NotFound covers AC A3: reading an absent artifact
// ref must return an error satisfying errors.Is(err, ports.ErrArtifactNotFound).
// No UpsertArtifact is called so the ref is guaranteed absent in the container's
// fresh schema.
func TestIntegration_ReadArtifact_NotFound(t *testing.T) {
	requireIntegration(t)
	t.Parallel()

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := startDgraphContainer(ctx, t)
	a := newAdapter(ctx, t, endpoint)

	absent := core.ArtifactRef{
		ArtifactID: "github.com/example/does-not-exist",
		Branch:     "main",
	}

	_, err := a.ReadArtifact(ctx, absent)
	if err == nil {
		t.Fatal("ReadArtifact: got nil error for absent artifact, want ErrArtifactNotFound")
	}
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Fatalf("ReadArtifact: errors.Is(err, ErrArtifactNotFound) == false; got %v", err)
	}
}

// TestIntegration_ReadArtifact_ScopeIsolation covers AC A4: writing artifact A
// must not cause reads for artifact B to succeed. Uses two distinct
// core.ArtifactRef values; only ref A is upserted; reading ref B must return
// ports.ErrArtifactNotFound.
func TestIntegration_ReadArtifact_ScopeIsolation(t *testing.T) {
	requireIntegration(t)
	t.Parallel()

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := startDgraphContainer(ctx, t)
	a := newAdapter(ctx, t, endpoint)

	refA := core.ArtifactRef{
		ArtifactID: "github.com/example/scope-isolation-a",
		Branch:     "main",
	}
	refB := core.ArtifactRef{
		ArtifactID: "github.com/example/scope-isolation-b",
		Branch:     "main",
	}

	// Write only artifact A.
	if err := a.UpsertArtifact(ctx, refA, ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/scope-isolation-a",
		IngestTimestamp: time.Now().UTC().Truncate(time.Second),
	}); err != nil {
		t.Fatalf("UpsertArtifact refA: %v", err)
	}

	// Reading artifact A must succeed.
	if _, err := a.ReadArtifact(ctx, refA); err != nil {
		t.Fatalf("ReadArtifact refA: %v", err)
	}

	// Reading artifact B (never upserted) must miss with ErrArtifactNotFound.
	_, err := a.ReadArtifact(ctx, refB)
	if err == nil {
		t.Fatal("ReadArtifact refB: got nil error for absent artifact, want ErrArtifactNotFound")
	}
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Fatalf("ReadArtifact refB: errors.Is(err, ErrArtifactNotFound) == false; got %v", err)
	}
}

// TestIntegration_ReadArtifact_Concurrent covers AC A5: concurrent ReadArtifact
// calls issued against a single shared *Adapter must all succeed and return the
// correct ArtifactMeta. The test fans out 8 raw goroutines (the dgo client pool
// is goroutine-safe) and uses sync.WaitGroup so the parent test blocks until all
// goroutines finish — the Go race detector exercises concurrent access under -race.
//
// Note: t.Run + t.Parallel is intentionally NOT used here. Parallel subtests
// pause until the parent test returns; if the parent holds a context with
// defer cancel(), that cancel fires before the subtests resume, causing
// context.Canceled on every call. Raw goroutines + wg.Wait() is the correct
// shape for intra-test goroutine fan-out.
func TestIntegration_ReadArtifact_Concurrent(t *testing.T) {
	requireIntegration(t)
	t.Parallel()

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := startDgraphContainer(ctx, t)
	a := newAdapter(ctx, t, endpoint)

	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/artifact-read-concurrent",
		Branch:     "main",
	}
	meta := ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/artifact-read-concurrent",
		IngestTimestamp: time.Now().UTC().Truncate(time.Second),
		ContentHash:     "sha256:concurrent",
		Description:     "concurrent read test artifact",
	}

	if err := a.UpsertArtifact(ctx, ref, meta); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	const fanOut = 8
	var wg sync.WaitGroup
	wg.Add(fanOut)

	errs := make(chan error, fanOut)
	for i := 0; i < fanOut; i++ {
		i := i
		go func() {
			defer wg.Done()
			got, err := a.ReadArtifact(ctx, ref)
			if err != nil {
				errs <- fmt.Errorf("goroutine %d: %w", i, err)
				return
			}
			if got.SourceURL != meta.SourceURL {
				errs <- fmt.Errorf("goroutine %d: SourceURL = %q, want %q", i, got.SourceURL, meta.SourceURL)
				return
			}
			if got.ContentHash != meta.ContentHash {
				errs <- fmt.Errorf("goroutine %d: ContentHash = %q, want %q", i, got.ContentHash, meta.ContentHash)
				return
			}
		}()
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Error(err)
	}
}

// TestIntegration_ArtifactService_Smoke covers AC A6: one live smoke path wires
// the real *Adapter through artifact.New(storage).Get to prove the service
// facade delegates correctly to the adapter without a separate service-package
// integration harness. The test is intentionally minimal — a single happy-path
// round-trip via the service interface.
func TestIntegration_ArtifactService_Smoke(t *testing.T) {
	requireIntegration(t)
	t.Parallel()

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()

	endpoint := startDgraphContainer(ctx, t)
	a := newAdapter(ctx, t, endpoint)

	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/artifact-service-smoke",
		Branch:     "main",
	}
	meta := ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/artifact-service-smoke",
		IngestTimestamp: time.Now().UTC().Truncate(time.Second),
		ContentHash:     "sha256:smoke",
		Description:     "service smoke test artifact",
	}

	// Seed via the adapter directly (service has no write path).
	if err := a.UpsertArtifact(ctx, ref, meta); err != nil {
		t.Fatalf("UpsertArtifact: %v", err)
	}

	// Read via the service facade — the indirection under test.
	svc := artifact.New(a)
	got, err := svc.Get(ctx, ref)
	if err != nil {
		t.Fatalf("artifact.Service.Get: %v", err)
	}

	if got.SourceURL != meta.SourceURL {
		t.Errorf("SourceURL: got %q, want %q", got.SourceURL, meta.SourceURL)
	}
	if got.ContentHash != meta.ContentHash {
		t.Errorf("ContentHash: got %q, want %q", got.ContentHash, meta.ContentHash)
	}
	if got.Description != meta.Description {
		t.Errorf("Description: got %q, want %q", got.Description, meta.Description)
	}
	wantTS := meta.IngestTimestamp.Truncate(time.Second)
	gotTS := got.IngestTimestamp.UTC().Truncate(time.Second)
	if !gotTS.Equal(wantTS) {
		t.Errorf("IngestTimestamp: got %v, want %v", gotTS, wantTS)
	}

	// Also verify the service propagates ErrArtifactNotFound correctly.
	absent := core.ArtifactRef{
		ArtifactID: "github.com/example/artifact-service-smoke-absent",
		Branch:     "main",
	}
	_, err = svc.Get(ctx, absent)
	if !errors.Is(err, ports.ErrArtifactNotFound) {
		t.Fatalf("artifact.Service.Get for absent ref: errors.Is(err, ErrArtifactNotFound) == false; got %v", err)
	}
}
