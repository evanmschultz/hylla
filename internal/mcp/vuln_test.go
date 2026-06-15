package mcp

import (
	"context"
	"errors"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// fixedDriftChecker is a real-data provider that returns a fixed set of
// DriftFinding values supplied at construction. It carries NO logic — it is a
// canned-data provider only (allowed per project rules), not a behavioral mock.
// Use it to feed known drift findings into handleVulnDrift so the test asserts
// the request→response mapping without faking DGraph behaviour.
type fixedDriftChecker struct {
	// findings is the canned slice returned by DepDrift.
	findings []ports.DriftFinding
	// err, when non-nil, is returned instead of findings.
	err error
}

// DepDrift implements ports.DriftChecker by returning the pre-set findings / err.
// Pure canned-data provider: no conditional branches on the input — that would
// make it a behavioral stub, which is forbidden per project rules.
func (f *fixedDriftChecker) DepDrift(_ context.Context, _ core.ArtifactRef) ([]ports.DriftFinding, error) {
	return f.findings, f.err
}

// ensure fixedDriftChecker satisfies ports.DriftChecker at compile time.
var _ ports.DriftChecker = (*fixedDriftChecker)(nil)

// driftFindings is the canned finding set used across sub-tests that expect
// a non-empty result. It covers all three DriftKind variants so the projection
// logic is exercised in one pass.
var driftFindings = []ports.DriftFinding{
	{
		Module:          "github.com/foo/bar",
		Ecosystem:       "go",
		ManifestVersion: "v1.2.0",
		LockVersion:     "v1.3.1",
		Kind:            ports.DriftVersionMismatch,
	},
	{
		Module:          "github.com/baz/qux",
		Ecosystem:       "go",
		ManifestVersion: "v0.4.0",
		LockVersion:     "",
		Kind:            ports.DriftMissingLock,
	},
	{
		Module:          "github.com/orphan/pkg",
		Ecosystem:       "go",
		ManifestVersion: "",
		LockVersion:     "v2.0.0",
		Kind:            ports.DriftOrphanLock,
	},
}

func TestHandleVulnDrift(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name          string
		in            vulnDriftInput
		checker       *fixedDriftChecker
		wantErr       bool
		wantCount     int
		wantArtifact  string
		wantFirstKind string
	}{
		{
			name:    "missing artifact_id rejected",
			in:      vulnDriftInput{scope: scope{ArtifactID: "", Branch: "main"}},
			checker: &fixedDriftChecker{findings: driftFindings},
			wantErr: true,
		},
		{
			name:    "missing branch rejected",
			in:      vulnDriftInput{scope: scope{ArtifactID: "repo-1", Branch: ""}},
			checker: &fixedDriftChecker{findings: driftFindings},
			wantErr: true,
		},
		{
			name:          "scoped call returns projected findings",
			in:            vulnDriftInput{scope: scope{ArtifactID: "repo-1", Branch: "main"}},
			checker:       &fixedDriftChecker{findings: driftFindings},
			wantCount:     3,
			wantArtifact:  "repo-1",
			wantFirstKind: string(ports.DriftVersionMismatch),
		},
		{
			name:         "no drift returns empty findings slice (not nil)",
			in:           vulnDriftInput{scope: scope{ArtifactID: "clean-repo", Branch: "main"}},
			checker:      &fixedDriftChecker{findings: []ports.DriftFinding{}},
			wantCount:    0,
			wantArtifact: "clean-repo",
		},
		{
			name:    "drift checker error propagated",
			in:      vulnDriftInput{scope: scope{ArtifactID: "repo-err", Branch: "main"}},
			checker: &fixedDriftChecker{err: errors.New("dgraph: query failed")},
			wantErr: true,
		},
	}

	for _, tc := range tests {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			srv, err := NewServer(&fakeStorage{}, WithDriftChecker(tc.checker))
			if err != nil {
				t.Fatalf("NewServer = %v", err)
			}

			_, out, err := srv.handleVulnDrift(context.Background(), nil, tc.in)
			if tc.wantErr {
				if err == nil {
					t.Fatal("want error, got nil")
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}

			// Echo field must match the requested artifact_id.
			if out.ArtifactID != tc.wantArtifact {
				t.Fatalf("artifact_id = %q, want %q", out.ArtifactID, tc.wantArtifact)
			}
			// Finding count must match expected.
			if len(out.Findings) != tc.wantCount {
				t.Fatalf("len(findings) = %d, want %d", len(out.Findings), tc.wantCount)
			}
			// When findings present, verify first entry kind projection.
			if tc.wantCount > 0 {
				if out.Findings[0].Kind != tc.wantFirstKind {
					t.Fatalf("findings[0].kind = %q, want %q", out.Findings[0].Kind, tc.wantFirstKind)
				}
				// Verify all DriftFinding fields project into the view correctly.
				want := driftFindings[0]
				got := out.Findings[0]
				if got.Module != want.Module {
					t.Fatalf("findings[0].module = %q, want %q", got.Module, want.Module)
				}
				if got.Ecosystem != want.Ecosystem {
					t.Fatalf("findings[0].ecosystem = %q, want %q", got.Ecosystem, want.Ecosystem)
				}
				if got.ManifestVersion != want.ManifestVersion {
					t.Fatalf("findings[0].manifest_version = %q, want %q", got.ManifestVersion, want.ManifestVersion)
				}
				if got.LockVersion != want.LockVersion {
					t.Fatalf("findings[0].lock_version = %q, want %q", got.LockVersion, want.LockVersion)
				}
			}
		})
	}
}

func TestWithDriftChecker_NilIsIgnored(t *testing.T) {
	t.Parallel()
	// A nil drift checker must be silently ignored — the server stays a READ-only
	// adapter without registering hylla_vuln_drift (no panic, no registration).
	srv, err := NewServer(&fakeStorage{}, WithDriftChecker(nil))
	if err != nil {
		t.Fatalf("NewServer with nil drift checker = %v", err)
	}
	if srv.driftChecker != nil {
		t.Fatal("expected driftChecker to be nil when WithDriftChecker(nil) passed")
	}
}

func TestHandleVulnDrift_NoDriftCheckerWired(t *testing.T) {
	t.Parallel()
	// A server constructed without WithDriftChecker must return an error from
	// handleVulnDrift (not panic), so the guard in the handler is exercised.
	srv, err := NewServer(&fakeStorage{})
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	_, _, err = srv.handleVulnDrift(context.Background(), nil, vulnDriftInput{
		scope: scope{ArtifactID: "x", Branch: "main"},
	})
	if err == nil {
		t.Fatal("want error when drift checker not configured, got nil")
	}
}
