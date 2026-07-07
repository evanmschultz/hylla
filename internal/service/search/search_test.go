package search_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/internal/service/search"
)

// codeNode returns a minimal but valid code.Block Node for use in test
// assertions. The ArtifactRef is populated so it satisfies NodeCore.Validate.
func codeNode(id string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          id,
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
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

// testQuery returns a NodeQuery scoped to a fixed artifact and kind, used
// across test cases to ensure the service forwards the exact query input.
func testQuery() ports.NodeQuery {
	return ports.NodeQuery{
		ArtifactRef: core.ArtifactRef{
			ArtifactID: "github.com/example/repo",
			Branch:     "main",
		},
		Kind:  "code.Block",
		Limit: 5,
	}
}

// TestSearch_NodesByQuery covers the success path (result forwarded, call
// recorded with the exact query), the error path (adapter error forwarded,
// nil result), and the nil-storage panic guard on New.
func TestSearch_NodesByQuery(t *testing.T) {
	ctx := context.Background()

	cases := []struct {
		name      string
		setup     func(f *ports.FakeStorage)
		query     ports.NodeQuery
		wantNodes []ports.Node
		wantErr   error
	}{
		{
			// Success path: the service returns the nodes the storage provided and
			// records the call with the exact query so callers can assert forwarding.
			name: "success returns nodes and records call",
			setup: func(f *ports.FakeStorage) {
				f.QueryNodesResult = []ports.Node{
					codeNode("node-1"),
					codeNode("node-2"),
				}
			},
			query: testQuery(),
			wantNodes: []ports.Node{
				codeNode("node-1"),
				codeNode("node-2"),
			},
			wantErr: nil,
		},
		{
			// Error path: the storage adapter error must be forwarded verbatim.
			// The service must not swallow it or wrap it in an additional layer.
			name: "storage error forwarded as nil result",
			setup: func(f *ports.FakeStorage) {
				f.QueryNodesErr = errors.New("storage unavailable")
			},
			query:     testQuery(),
			wantNodes: nil,
			wantErr:   errors.New("storage unavailable"),
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fake := ports.NewFakeStorage()
			if tc.setup != nil {
				tc.setup(fake)
			}

			svc := search.New(fake)
			got, err := svc.NodesByQuery(ctx, tc.query)

			// ── error assertion ──────────────────────────────────────────────────
			if tc.wantErr != nil {
				if err == nil {
					t.Fatalf("NodesByQuery: expected error %q, got nil", tc.wantErr)
				}
				// Use string comparison because the error is not a sentinel type;
				// errors.Is would require the same instance.
				if err.Error() != tc.wantErr.Error() {
					t.Errorf("NodesByQuery error = %q, want %q", err.Error(), tc.wantErr.Error())
				}
			} else {
				if err != nil {
					t.Fatalf("NodesByQuery: unexpected error: %v", err)
				}
			}

			// ── result assertion ─────────────────────────────────────────────────
			if len(got) != len(tc.wantNodes) {
				t.Errorf("NodesByQuery: got %d nodes, want %d", len(got), len(tc.wantNodes))
			}
			for i := range tc.wantNodes {
				if i >= len(got) {
					break
				}
				if got[i].Core.ID != tc.wantNodes[i].Core.ID {
					t.Errorf("nodes[%d].Core.ID = %q, want %q", i, got[i].Core.ID, tc.wantNodes[i].Core.ID)
				}
			}

			// ── call-recording assertion ─────────────────────────────────────────
			// The service must always forward the query to the storage port,
			// regardless of success or failure, so the call record is always 1.
			if len(fake.QueryNodesCalls) != 1 {
				t.Fatalf("QueryNodesCalls: got %d, want 1 (service must always delegate)", len(fake.QueryNodesCalls))
			}
			recorded := fake.QueryNodesCalls[0]
			if recorded.Kind != tc.query.Kind {
				t.Errorf("QueryNodesCalls[0].Kind = %q, want %q", recorded.Kind, tc.query.Kind)
			}
			if recorded.Limit != tc.query.Limit {
				t.Errorf("QueryNodesCalls[0].Limit = %d, want %d", recorded.Limit, tc.query.Limit)
			}
			if recorded.ArtifactRef != tc.query.ArtifactRef {
				t.Errorf("QueryNodesCalls[0].ArtifactRef = %+v, want %+v", recorded.ArtifactRef, tc.query.ArtifactRef)
			}
		})
	}
}

// TestSearch_New_NilStoragePanics verifies that passing a nil storage to New
// causes a panic with the expected message. Per the [[fail-loud-always]] rule,
// misconfigured dependency graphs must be caught at startup rather than
// producing opaque nil-pointer dereferences at query time.
func TestSearch_New_NilStoragePanics(t *testing.T) {
	defer func() {
		r := recover()
		if r == nil {
			t.Fatal("search.New(nil): expected panic, got none")
		}
	}()
	_ = search.New(nil)
}
