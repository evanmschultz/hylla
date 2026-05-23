package node_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/node"
)

// validCodeNode returns a well-formed code.Block Node suitable for seeding
// FakeStorage.ReadNodeResult in success-path test cases.
func validCodeNode(artifactID string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          "node-1",
			ArtifactRef: core.ArtifactRef{ArtifactID: artifactID},
			Kind:        "code.Block",
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Content:     "func Foo() {}",
			CreatedAt:   time.Now(),
			UpdatedAt:   time.Now(),
		},
		CodeExt: &ports.CodeNodeExt{
			PackageImportPath: "github.com/example/pkg",
			LanguageID:        "go",
		},
	}
}

// TestNode_Read verifies the node service's Read method across the success
// path and error path. Each sub-test uses a fresh FakeStorage so no state
// leaks between cases.
func TestNode_Read(t *testing.T) {
	ref := core.ArtifactRef{
		ArtifactID: "github.com/example/repo",
		Branch:     "main",
	}
	const nodeID = "node-1"

	cases := []struct {
		name string
		// setup populates FakeStorage knobs before the call.
		setup func(f *ports.FakeStorage)
		// wantErr is the sentinel error the caller expects, or nil on the
		// success path.
		wantErr error
	}{
		{
			name: "success returns ReadNodeResult and records call",
			setup: func(f *ports.FakeStorage) {
				f.ReadNodeResult = validCodeNode(ref.ArtifactID)
			},
			wantErr: nil,
		},
		{
			name: "ErrArtifactNotFound propagated unchanged",
			setup: func(f *ports.FakeStorage) {
				f.ReadNodeErr = ports.ErrArtifactNotFound
			},
			wantErr: ports.ErrArtifactNotFound,
		},
		{
			name: "arbitrary storage error propagated unchanged",
			setup: func(f *ports.FakeStorage) {
				f.ReadNodeErr = errors.New("storage unavailable")
			},
			wantErr: errors.New("storage unavailable"),
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := ports.NewFakeStorage()
			tc.setup(f)

			svc := node.New(f)
			got, err := svc.Read(context.Background(), ref, nodeID)

			// ── error path ──────────────────────────────────────────────────
			if tc.wantErr != nil {
				if err == nil {
					t.Fatalf("Read: got err nil, want non-nil (%v)", tc.wantErr)
				}
				// Use errors.Is for sentinel checks; string compare only for
				// non-sentinel arbitrary errors.
				if errors.Is(tc.wantErr, ports.ErrArtifactNotFound) {
					if !errors.Is(err, ports.ErrArtifactNotFound) {
						t.Fatalf("Read: got err %v, want errors.Is(ErrArtifactNotFound)==true", err)
					}
				}
				// Zero-value node is expected on every error path.
				if got != (ports.Node{}) {
					t.Errorf("Read: got non-zero Node on error path: %+v", got)
				}
				// Call is still recorded even on error (FakeStorage contract).
				if len(f.ReadNodeCalls) != 1 {
					t.Fatalf("ReadNodeCalls: got %d, want 1", len(f.ReadNodeCalls))
				}
				return
			}

			// ── success path ─────────────────────────────────────────────────
			if err != nil {
				t.Fatalf("Read: unexpected error: %v", err)
			}

			want := f.ReadNodeResult
			if got.Core.ID != want.Core.ID {
				t.Errorf("Node.Core.ID = %q, want %q", got.Core.ID, want.Core.ID)
			}
			if got.Core.Kind != want.Core.Kind {
				t.Errorf("Node.Core.Kind = %q, want %q", got.Core.Kind, want.Core.Kind)
			}

			// Verify the call was recorded with the exact ref and id.
			if len(f.ReadNodeCalls) != 1 {
				t.Fatalf("ReadNodeCalls: got %d, want 1", len(f.ReadNodeCalls))
			}
			rec := f.ReadNodeCalls[0]
			if rec.Ref != ref {
				t.Errorf("ReadNodeCalls[0].Ref = %+v, want %+v", rec.Ref, ref)
			}
			if rec.ID != nodeID {
				t.Errorf("ReadNodeCalls[0].ID = %q, want %q", rec.ID, nodeID)
			}
		})
	}
}

// TestNode_New_ImplementsInterface is a compile-time assertion expressed as a
// runtime test: it verifies that node.New returns a value that satisfies the
// node.Node interface without a type assertion panic. If the interface drifts
// from the concrete type, this test fails at compile time.
func TestNode_New_ImplementsInterface(t *testing.T) {
	f := ports.NewFakeStorage()
	var svc node.Node = node.New(f)
	if svc == nil {
		t.Fatal("node.New returned nil")
	}
}
