package ports_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/batch"
	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Compile-time interface-satisfaction assertion. This declaration causes a
// compile error immediately if FakeStorage drifts from the StoragePort
// interface — no test run needed to catch the mismatch.
var _ ports.StoragePort = (*ports.FakeStorage)(nil)

// validCodeNode returns a well-formed code.Block Node suitable for use in
// write-method tests. It exercises the composition pattern by setting CodeExt.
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
			Signature:         "func Foo()",
			Visibility:        "public",
		},
	}
}

// validDocNode returns a well-formed doc.Section Node suitable for use in
// write-method tests. It exercises the composition pattern by setting DocExt.
func validDocNode(artifactID string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          "node-2",
			ArtifactRef: core.ArtifactRef{ArtifactID: artifactID},
			Kind:        "doc.Section",
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Content:     "## Overview",
			CreatedAt:   time.Now(),
			UpdatedAt:   time.Now(),
		},
		DocExt: &ports.DocNodeExt{
			HeadingLevel: 2,
		},
	}
}

// validEdge returns a well-formed Edge suitable for use in write-method tests.
// Per droplet_11_3 R3 (2026-05-22) the Edge struct gained an ArtifactRef field
// that Edge.Validate requires to be fully populated (both ArtifactID and
// Branch non-empty). Per droplet_45_1b R2, the ConfidenceTier and Provenance
// fields are required; validEdge populates them with EXTRACTED tier.
// Tests that exercise the validation-pass path must populate it; tests
// asserting a validation-fail path on a different field can still pre-populate
// ArtifactRef and ConfidenceTier to isolate the specific invariant under test.
func validEdge() ports.Edge {
	return ports.Edge{
		SourceNodeID:   "node-1",
		TargetNodeID:   "node-2",
		RelationKind:   "implements",
		AlgoProvenance: "embedding-cosine@v0.3.1",
		AlgoConfidence: 0.92,
		ArtifactRef: core.ArtifactRef{
			ArtifactID: "github.com/example/repo",
			Branch:     "main",
		},
		Version:        core.Version{Start: 1, End: core.OpenVersionEnd},
		ConfidenceTier: ports.EXTRACTED,
		Provenance: ports.EdgeProvenance{
			SourceFile:   "",
			SourceRegion: "",
		},
	}
}

// TestFakeStorage_UpsertArtifact verifies UpsertArtifact records calls and
// returns the configured error.
func TestFakeStorage_UpsertArtifact(t *testing.T) {
	ctx := context.Background()
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}
	meta := ports.ArtifactMeta{
		SourceURL:       "https://github.com/example/repo",
		IngestTimestamp: time.Now(),
		ContentHash:     "abc123",
	}

	t.Run("success records call", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		if err := sp.UpsertArtifact(ctx, ref, meta); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.UpsertArtifactCalls) != 1 {
			t.Fatalf("UpsertArtifactCalls: got %d, want 1", len(f.UpsertArtifactCalls))
		}
		if f.UpsertArtifactCalls[0].Ref != ref {
			t.Errorf("Ref = %+v, want %+v", f.UpsertArtifactCalls[0].Ref, ref)
		}
		if f.UpsertArtifactCalls[0].Meta.SourceURL != meta.SourceURL {
			t.Errorf("Meta.SourceURL = %q, want %q", f.UpsertArtifactCalls[0].Meta.SourceURL, meta.SourceURL)
		}
	})

	t.Run("injected error returned", func(t *testing.T) {
		sentinel := errors.New("upsert failed")
		f := ports.NewFakeStorage()
		f.UpsertArtifactErr = sentinel
		var sp ports.StoragePort = f
		err := sp.UpsertArtifact(ctx, ref, meta)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
		// Call is still recorded even on error.
		if len(f.UpsertArtifactCalls) != 1 {
			t.Errorf("UpsertArtifactCalls: got %d, want 1", len(f.UpsertArtifactCalls))
		}
	})
}

// TestFakeStorage_DeleteArtifact verifies DeleteArtifact records calls and
// returns the configured error.
func TestFakeStorage_DeleteArtifact(t *testing.T) {
	ctx := context.Background()
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

	t.Run("success records call", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		if err := sp.DeleteArtifact(ctx, ref); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.DeleteArtifactCalls) != 1 {
			t.Fatalf("DeleteArtifactCalls: got %d, want 1", len(f.DeleteArtifactCalls))
		}
		if f.DeleteArtifactCalls[0] != ref {
			t.Errorf("Ref = %+v, want %+v", f.DeleteArtifactCalls[0], ref)
		}
	})

	t.Run("injected error returned", func(t *testing.T) {
		sentinel := errors.New("delete failed")
		f := ports.NewFakeStorage()
		f.DeleteArtifactErr = sentinel
		var sp ports.StoragePort = f
		err := sp.DeleteArtifact(ctx, ref)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
		if len(f.DeleteArtifactCalls) != 1 {
			t.Errorf("DeleteArtifactCalls: got %d, want 1", len(f.DeleteArtifactCalls))
		}
	})
}

// TestFakeStorage_WriteNode verifies WriteNode records calls on success and
// returns configured storage errors. Validation-failure behaviour is covered
// exhaustively by TestFakeStorage_WriteNode_ValidationMatrix.
func TestFakeStorage_WriteNode(t *testing.T) {
	ctx := context.Background()

	t.Run("success with valid code node records call", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		node := validCodeNode("github.com/example/repo")
		if err := sp.WriteNode(ctx, node); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.WriteNodeCalls) != 1 {
			t.Fatalf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
		}
		if f.WriteNodeCalls[0].Core.ID != node.Core.ID {
			t.Errorf("node.Core.ID = %q, want %q", f.WriteNodeCalls[0].Core.ID, node.Core.ID)
		}
	})

	t.Run("injected storage error recorded after valid node", func(t *testing.T) {
		sentinel := errors.New("storage error")
		f := ports.NewFakeStorage()
		f.WriteNodeErr = sentinel
		var sp ports.StoragePort = f
		node := validCodeNode("github.com/example/repo")
		err := sp.WriteNode(ctx, node)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
		// Validation passed — call is recorded even though the storage error fires.
		if len(f.WriteNodeCalls) != 1 {
			t.Errorf("WriteNodeCalls: got %d, want 1 (call should be recorded when validation passes)", len(f.WriteNodeCalls))
		}
	})
}

// TestFakeStorage_WriteNode_ValidationMatrix covers the full NodeCore.Validate
// branch matrix across all four recognised Kind prefixes (code.*, doc.*,
// concept.*, paper.*) plus universal guards and the unknown-prefix
// extensibility contract.
//
// Matrix shape:
//
//	4 prefixes × 3 ext-states (happy / ExtNil / ExtraExtSet)  = 12 cases
//	2 universal guards (empty Kind, empty ArtifactID)          =  2 cases
//	1 unknown-prefix extensibility contract (ADV-2)            =  1 case
//	                                                           ─────────
//	                                                            15 cases
//
// Each case creates a fresh FakeStorage so state never leaks between rows.
// On wantErr=true the call must NOT be recorded; on wantErr=false the call
// MUST be recorded exactly once.
func TestFakeStorage_WriteNode_ValidationMatrix(t *testing.T) {
	ctx := context.Background()

	cases := []struct {
		name    string
		node    ports.Node
		wantErr bool
	}{
		// ── code.* ───────────────────────────────────────────────────────────

		{
			// Happy path: code.Block with CodeExt set, all others nil.
			name: "code_happy_CodeExt_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "c1",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "code.Block",
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
			wantErr: false,
		},
		{
			// CE-4 (storage.go:147-152): code.Block with CodeExt set but DocExt
			// also set — validation must reject the extra pointer.
			name: "code_ExtraExtSet_DocExt_also_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "c2",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "code.Block",
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
				DocExt:  &ports.DocNodeExt{},
			},
			wantErr: true,
		},
		{
			// storage.go:144-146: code.Block with CodeExt nil — validation must
			// reject because the required pointer is absent.
			name: "code_ExtNil_CodeExt_nil",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "c3",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "code.Block",
				},
				CodeExt: nil,
			},
			wantErr: true,
		},

		// ── doc.* ────────────────────────────────────────────────────────────

		{
			// Happy path: doc.Section with DocExt set, all others nil.
			name: "doc_happy_DocExt_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "d1",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "doc.Section",
				},
				DocExt: &ports.DocNodeExt{HeadingLevel: 2},
			},
			wantErr: false,
		},
		{
			// storage.go:157-162: doc.Section with DocExt set but CodeExt also
			// set — validation must reject the extra pointer.
			name: "doc_ExtraExtSet_CodeExt_also_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "d2",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "doc.Section",
				},
				DocExt:  &ports.DocNodeExt{},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
			wantErr: true,
		},
		{
			// CE-5 (storage.go:154-156): doc.Section with DocExt nil — validation
			// must reject because the required pointer is absent.
			name: "doc_ExtNil_DocExt_nil",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "d3",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "doc.Section",
				},
				DocExt: nil,
			},
			wantErr: true,
		},

		// ── concept.* ────────────────────────────────────────────────────────

		{
			// CE-3 (storage.go:163-166): concept.Concept with ConceptExt set.
			// Happy path — all other ext pointers nil.
			name: "concept_happy_ConceptExt_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "k1",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "concept.Concept",
				},
				ConceptExt: &ports.ConceptNodeExt{Slug: "dependency-injection"},
			},
			wantErr: false,
		},
		{
			// CE-3 (storage.go:167-172): concept.Concept with ConceptExt set but
			// CodeExt also set — validation must reject the extra pointer.
			name: "concept_ExtraExtSet_CodeExt_also_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "k2",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "concept.Concept",
				},
				ConceptExt: &ports.ConceptNodeExt{Slug: "dependency-injection"},
				CodeExt:    &ports.CodeNodeExt{LanguageID: "go"},
			},
			wantErr: true,
		},
		{
			// CE-3 (storage.go:163-166): concept.Concept with ConceptExt nil —
			// validation must reject because the required pointer is absent.
			name: "concept_ExtNil_ConceptExt_nil",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "k3",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "concept.Concept",
				},
				ConceptExt: nil,
			},
			wantErr: true,
		},

		// ── paper.* ──────────────────────────────────────────────────────────

		{
			// CE-3 (storage.go:173-176): paper.Paper with PaperExt set.
			// Happy path — all other ext pointers nil.
			name: "paper_happy_PaperExt_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "p1",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "paper.Paper",
				},
				PaperExt: &ports.PaperNodeExt{DOI: "10.1145/3563213"},
			},
			wantErr: false,
		},
		{
			// CE-3 (storage.go:177-182): paper.Paper with PaperExt set but CodeExt
			// also set — validation must reject the extra pointer.
			name: "paper_ExtraExtSet_CodeExt_also_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "p2",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "paper.Paper",
				},
				PaperExt: &ports.PaperNodeExt{DOI: "10.1145/3563213"},
				CodeExt:  &ports.CodeNodeExt{LanguageID: "go"},
			},
			wantErr: true,
		},
		{
			// CE-3 (storage.go:173-176): paper.Paper with PaperExt nil —
			// validation must reject because the required pointer is absent.
			name: "paper_ExtNil_PaperExt_nil",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "p3",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "paper.Paper",
				},
				PaperExt: nil,
			},
			wantErr: true,
		},

		// ── universal guards ─────────────────────────────────────────────────

		{
			// CE-2 (storage.go:136-138): ArtifactRef.ArtifactID empty — the
			// universal ArtifactID guard fires before the switch.
			name: "universal_empty_ArtifactID",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:   "u1",
					Kind: "code.Block",
					// ArtifactRef.ArtifactID intentionally empty.
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
			wantErr: true,
		},
		{
			// storage.go:133-135: Kind empty — the universal Kind guard fires
			// before the ArtifactID guard and before the switch.
			name: "universal_empty_Kind",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "u2",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					// Kind intentionally empty.
				},
			},
			wantErr: true,
		},

		// ── unknown-prefix extensibility contract (ADV-2) ────────────────────

		{
			// storage.go:185: unknown prefix falls through the switch to
			// "return nil". This is the extensibility hook for future Kind
			// families — an unrecognised prefix with no *Ext pointer is accepted
			// without error. Consumers registering new prefixes must not break
			// against the current four-prefix switch. This test documents and
			// locks the contract.
			name: "unknown_prefix_accepted_no_ext",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "x1",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "structural.Node",
					// No *Ext set — unknown prefix, no extension requirement.
				},
			},
			wantErr: false,
		},

		// ── dep.* ────────────────────────────────────────────────────────────

		{
			// Happy path: dep.Module with DepExt set, all other Ext pointers nil.
			// Exercises the "dep." prefix case added by the dep-node family drop.
			name: "dep_happy_DepExt_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "dep1",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "dep.Module",
				},
				DepExt: &ports.DepNodeExt{
					Name:      "github.com/foo/bar",
					Version:   "v1.2.3",
					Surface:   "manifest",
					Ecosystem: "go",
				},
			},
			wantErr: false,
		},
		{
			// dep.Module with DepExt nil — validation must reject because the
			// required pointer is absent.
			name: "dep_ExtNil_DepExt_nil",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "dep2",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "dep.Module",
				},
				DepExt: nil,
			},
			wantErr: true,
		},
		{
			// dep.Module with DepExt set but CodeExt also set — validation must
			// reject the extra pointer. Only DepExt should be non-nil for dep.*.
			name: "dep_ExtraExtSet_CodeExt_also_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "dep3",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "dep.Module",
				},
				DepExt:  &ports.DepNodeExt{Name: "github.com/foo/bar", Surface: "manifest", Ecosystem: "go"},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
			wantErr: true,
		},
		{
			// A non-dep node (code.Block) with DepExt set — validation must reject
			// because DepExt must be nil when Core.Kind does not start with "dep.".
			name: "non_dep_node_DepExt_stray_set",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "dep4",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "code.Block",
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
				DepExt:  &ports.DepNodeExt{Name: "github.com/foo/bar"},
			},
			wantErr: true,
		},

		// ── locator contract (§6.7.5) ────────────────────────────────────

		{
			// droplet_20_2: Position non-nil with FilePath empty — fail per
			// §6.7.5. Byte-addressed region requires file context.
			name: "locator_Position_non_nil_FilePath_empty",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "loc1",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "code.Block",
					Position: &core.Position{
						StartByte: 0,
						EndByte:   10,
						StartLine: 1,
						EndLine:   1,
					},
					FilePath: "", // Invalid: Position non-nil requires FilePath non-empty.
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
			wantErr: true,
		},
		{
			// droplet_20_2: Position non-nil with FilePath set — valid per
			// §6.7.5. Both conditions satisfied.
			name: "locator_Position_non_nil_FilePath_non_empty",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "loc2",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "code.Block",
					Position: &core.Position{
						StartByte: 0,
						EndByte:   10,
						StartLine: 1,
						EndLine:   1,
					},
					FilePath: "main.go",
				},
				CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
			},
			wantErr: false,
		},
		{
			// droplet_20_2: Position nil with FilePath empty — valid per
			// §6.7.5. Nil Position permits empty FilePath.
			name: "locator_Position_nil_FilePath_empty",
			node: ports.Node{
				Core: ports.NodeCore{
					ID:          "loc3",
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
					Kind:        "concept.Concept",
					Position:    nil,
					FilePath:    "",
				},
				ConceptExt: &ports.ConceptNodeExt{Slug: "design-pattern"},
			},
			wantErr: false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := ports.NewFakeStorage()
			var sp ports.StoragePort = f
			err := sp.WriteNode(ctx, tc.node)
			if tc.wantErr {
				if err == nil {
					t.Fatal("expected validation error, got nil")
				}
				if len(f.WriteNodeCalls) != 0 {
					t.Errorf("WriteNodeCalls: got %d, want 0 (validation failure must not record)", len(f.WriteNodeCalls))
				}
			} else {
				if err != nil {
					t.Fatalf("unexpected error: %v", err)
				}
				if len(f.WriteNodeCalls) != 1 {
					t.Fatalf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
				}
			}
		})
	}
}

// TestNodeCoreValidate_DocDoc_RawBlobRequired verifies the FIX 2 lossless-anchor
// invariant: a doc.Doc node MUST carry a non-nil RawBlob (SPEC §6.6.6). A
// doc.Doc without RawBlob must be rejected; a doc.Doc with a valid RawBlob (and
// all other doc.* invariants satisfied) must be accepted.
func TestNodeCoreValidate_DocDoc_RawBlobRequired(t *testing.T) {
	ctx := context.Background()

	const validHash = "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2"

	t.Run("doc.Doc without RawBlob rejected", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		node := ports.Node{
			Core: ports.NodeCore{
				ID:          "doc-1",
				ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
				Kind:        "doc.Doc",
				RawBlob:     nil, // missing lossless anchor — must be rejected
			},
			DocExt: &ports.DocNodeExt{},
		}
		err := sp.WriteNode(ctx, node)
		if err == nil {
			t.Fatal("expected validation error for doc.Doc with nil RawBlob, got nil")
		}
		if len(f.WriteNodeCalls) != 0 {
			t.Errorf("WriteNodeCalls: got %d, want 0 (validation failure must not record)", len(f.WriteNodeCalls))
		}
	})

	t.Run("doc.Doc with valid RawBlob accepted", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		node := ports.Node{
			Core: ports.NodeCore{
				ID:          "doc-2",
				ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
				Kind:        "doc.Doc",
				RawBlob: &ports.BlobRef{
					Hash:        validHash,
					ContentType: "application/pdf",
					ByteLen:     1024,
				},
			},
			DocExt: &ports.DocNodeExt{},
		}
		err := sp.WriteNode(ctx, node)
		if err != nil {
			t.Fatalf("unexpected error for doc.Doc with valid RawBlob: %v", err)
		}
		if len(f.WriteNodeCalls) != 1 {
			t.Errorf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
		}
	})

	t.Run("doc.Section (non-Doc) without RawBlob accepted", func(t *testing.T) {
		// Only doc.Doc enforces the RawBlob requirement; other doc.* sub-kinds
		// are not constrained by this invariant.
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		node := ports.Node{
			Core: ports.NodeCore{
				ID:          "doc-3",
				ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
				Kind:        "doc.Section",
				RawBlob:     nil, // doc.Section does not require RawBlob
			},
			DocExt: &ports.DocNodeExt{HeadingLevel: 1},
		}
		err := sp.WriteNode(ctx, node)
		if err != nil {
			t.Fatalf("unexpected error for doc.Section without RawBlob: %v", err)
		}
		if len(f.WriteNodeCalls) != 1 {
			t.Errorf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
		}
	})
}

// TestFakeStorage_WriteNodes verifies WriteNodes enforces all-or-nothing
// validation and exercises the mixed Code+Doc composition pattern.
func TestFakeStorage_WriteNodes(t *testing.T) {
	ctx := context.Background()

	t.Run("success batch with mixed Code and Doc nodes records call", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		nodes := []ports.Node{
			validCodeNode("github.com/example/repo"),
			validDocNode("github.com/example/repo"),
		}
		if err := sp.WriteNodes(ctx, nodes); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.WriteNodesCalls) != 1 {
			t.Fatalf("WriteNodesCalls: got %d, want 1", len(f.WriteNodesCalls))
		}
		batch := f.WriteNodesCalls[0]
		if len(batch) != 2 {
			t.Fatalf("batch len: got %d, want 2", len(batch))
		}
		// Verify composition: first node has CodeExt, second has DocExt.
		if batch[0].CodeExt == nil {
			t.Error("batch[0].CodeExt: got nil, want non-nil (code node)")
		}
		if batch[1].DocExt == nil {
			t.Error("batch[1].DocExt: got nil, want non-nil (doc node)")
		}
	})

	t.Run("all-or-nothing: one invalid node in batch records zero", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		invalidNode := ports.Node{
			Core: ports.NodeCore{
				ID:          "bad",
				ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
				Kind:        "code.Block",
				// CodeExt nil — validation failure.
			},
		}
		nodes := []ports.Node{
			validCodeNode("github.com/example/repo"),
			invalidNode,
		}
		err := sp.WriteNodes(ctx, nodes)
		if err == nil {
			t.Fatal("expected validation error, got nil")
		}
		// All-or-nothing: batch must NOT be recorded.
		if len(f.WriteNodesCalls) != 0 {
			t.Errorf("WriteNodesCalls: got %d, want 0 (all-or-nothing on validation failure)", len(f.WriteNodesCalls))
		}
	})

	t.Run("injected WriteNodesErr returned after valid batch", func(t *testing.T) {
		committed := validCodeNode("github.com/example/repo")
		failedNode := validDocNode("github.com/example/repo")
		batchErr := &batch.Result[ports.Node]{
			Succeeded: []ports.Node{committed},
			Failed: []batch.Failure[ports.Node]{
				{
					Item: failedNode,
					Err:  errors.New("write timeout"),
				},
			},
		}
		f := ports.NewFakeStorage()
		f.WriteNodesErr = batchErr
		var sp ports.StoragePort = f
		nodes := []ports.Node{
			validCodeNode("github.com/example/repo"),
		}
		err := sp.WriteNodes(ctx, nodes)
		if err == nil {
			t.Fatal("expected *batch.Result[Node], got nil")
		}
		var bwe *batch.Result[ports.Node]
		if !errors.As(err, &bwe) {
			t.Fatalf("err is not *batch.Result[Node]: %v", err)
		}
		if len(bwe.Succeeded) != 1 {
			t.Errorf("Succeeded: got %d, want 1", len(bwe.Succeeded))
		}
		if len(bwe.Failed) != 1 {
			t.Errorf("Failed: got %d, want 1", len(bwe.Failed))
		}
		// Batch is still recorded (validation passed before the storage error).
		if len(f.WriteNodesCalls) != 1 {
			t.Errorf("WriteNodesCalls: got %d, want 1", len(f.WriteNodesCalls))
		}
	})
}

// TestFakeStorage_WriteEdge verifies WriteEdge enforces validation before
// recording and returns configured errors.
func TestFakeStorage_WriteEdge(t *testing.T) {
	ctx := context.Background()

	cases := []struct {
		name    string
		edge    ports.Edge
		wantErr bool
	}{
		{
			name:    "valid edge recorded",
			edge:    validEdge(),
			wantErr: false,
		},
		{
			// R3 (2026-05-22, droplet_11_3 A11): empty ArtifactRef.ArtifactID
			// is the FIRST invariant Edge.Validate checks per the [[fail-loud-always]]
			// discipline. An unscoped edge cannot be persisted to DGraph
			// without violating §3.1.1 foundation-key.
			name: "empty ArtifactRef ArtifactID rejected",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "",
					Branch:     "main",
				},
				ConfidenceTier: ports.EXTRACTED,
			},
			wantErr: true,
		},
		{
			// R3 (2026-05-22, droplet_11_3 A11): empty ArtifactRef.Branch is
			// rejected per the [[fail-loud-always]] discipline — DGraph rows
			// scoped to (artifact_id, "") would silently shadow valid rows
			// from the canonical branch.
			name: "empty ArtifactRef Branch rejected",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "",
				},
				ConfidenceTier: ports.EXTRACTED,
			},
			wantErr: true,
		},
		{
			name: "empty SourceNodeID rejected",
			edge: ports.Edge{
				SourceNodeID:   "",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.EXTRACTED,
			},
			wantErr: true,
		},
		{
			name: "empty RelationKind rejected",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.EXTRACTED,
			},
			wantErr: true,
		},
		{
			name: "AlgoConfidence out of range rejected",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 1.5, // outside [0.0, 1.0]
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.EXTRACTED,
			},
			wantErr: true,
		},
		{
			name: "empty AlgoProvenance rejected",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.EXTRACTED,
			},
			wantErr: true,
		},
		{
			// CE-1 (storage.go:376-378): TargetNodeID empty — mirrors the
			// existing SourceNodeID-empty case for symmetric invariant coverage.
			name: "empty TargetNodeID rejected",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.EXTRACTED,
			},
			wantErr: true,
		},
		{
			// droplet_45_1b R2: empty ConfidenceTier (zero value) is rejected
			// per fail-loud discipline. Must be one of three constants.
			name: "empty ConfidenceTier rejected",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: "", // invalid: empty
			},
			wantErr: true,
		},
		{
			// droplet_45_1b R2: unknown/garbage ConfidenceTier is rejected
			// per fail-loud discipline.
			name: "unknown ConfidenceTier rejected",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.ConfidenceTier("GARBAGE"),
			},
			wantErr: true,
		},
		{
			// droplet_45_1b R3: EXTRACTED tier is valid — per SPEC §6.7.8.
			name: "EXTRACTED ConfidenceTier accepted",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.EXTRACTED,
			},
			wantErr: false,
		},
		{
			// droplet_45_1b R3: INFERRED tier is valid — per SPEC §6.7.8.
			// This group (DROP_45) does not produce INFERRED edges, but the tier
			// is a valid schema value and Validate must accept it.
			name: "INFERRED ConfidenceTier accepted",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.INFERRED,
			},
			wantErr: false,
		},
		{
			// droplet_45_1b R3: AMBIGUOUS tier is valid — per SPEC §6.7.8.
			// This group (DROP_45) does not produce AMBIGUOUS edges, but the tier
			// is a valid schema value and Validate must accept it.
			name: "AMBIGUOUS ConfidenceTier accepted",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.AMBIGUOUS,
			},
			wantErr: false,
		},
		{
			// droplet_45_1b R5: existing invariants still enforced — empty
			// SourceNodeID rejects even when ConfidenceTier is valid.
			name: "empty SourceNodeID still rejected (tier valid)",
			edge: ports.Edge{
				SourceNodeID:   "", // invalid
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.EXTRACTED, // valid
			},
			wantErr: true,
		},
		{
			// droplet_45_1b R6: provenance fields round-trip — valid edge with
			// Provenance set.
			name: "valid edge with Provenance fields",
			edge: ports.Edge{
				SourceNodeID:   "node-1",
				TargetNodeID:   "node-2",
				RelationKind:   "implements",
				AlgoProvenance: "embedding-cosine@v0.3.1",
				AlgoConfidence: 0.8,
				ArtifactRef: core.ArtifactRef{
					ArtifactID: "github.com/example/repo",
					Branch:     "main",
				},
				ConfidenceTier: ports.INFERRED,
				Provenance: ports.EdgeProvenance{
					SourceFile:   "config.yaml",
					SourceRegion: "0-150",
				},
			},
			wantErr: false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := ports.NewFakeStorage()
			var sp ports.StoragePort = f
			err := sp.WriteEdge(ctx, tc.edge)
			if tc.wantErr {
				if err == nil {
					t.Fatal("expected validation error, got nil")
				}
				if len(f.WriteEdgeCalls) != 0 {
					t.Errorf("WriteEdgeCalls: got %d, want 0 (validation failure must not record)", len(f.WriteEdgeCalls))
				}
			} else {
				if err != nil {
					t.Fatalf("unexpected error: %v", err)
				}
				if len(f.WriteEdgeCalls) != 1 {
					t.Fatalf("WriteEdgeCalls: got %d, want 1", len(f.WriteEdgeCalls))
				}
				if f.WriteEdgeCalls[0].SourceNodeID != tc.edge.SourceNodeID {
					t.Errorf("SourceNodeID = %q, want %q", f.WriteEdgeCalls[0].SourceNodeID, tc.edge.SourceNodeID)
				}
			}
		})
	}
}

// TestFakeStorage_WriteEdges verifies WriteEdges enforces all-or-nothing edge
// validation and returns the configured batch error.
func TestFakeStorage_WriteEdges(t *testing.T) {
	ctx := context.Background()

	t.Run("success batch records call", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		edges := []ports.Edge{validEdge(), validEdge()}
		edges[1].SourceNodeID = "node-3"
		edges[1].TargetNodeID = "node-4"
		if err := sp.WriteEdges(ctx, edges); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.WriteEdgesCalls) != 1 {
			t.Fatalf("WriteEdgesCalls: got %d, want 1", len(f.WriteEdgesCalls))
		}
		if len(f.WriteEdgesCalls[0]) != 2 {
			t.Errorf("batch len: got %d, want 2", len(f.WriteEdgesCalls[0]))
		}
	})

	t.Run("all-or-nothing: one invalid edge in batch records zero", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		invalidEdge := ports.Edge{
			// SourceNodeID empty — validation failure.
			TargetNodeID:   "node-2",
			RelationKind:   "implements",
			AlgoProvenance: "test@v1",
			AlgoConfidence: 0.5,
			ArtifactRef: core.ArtifactRef{
				ArtifactID: "github.com/example/repo",
				Branch:     "main",
			},
			ConfidenceTier: ports.EXTRACTED,
		}
		edges := []ports.Edge{validEdge(), invalidEdge}
		err := sp.WriteEdges(ctx, edges)
		if err == nil {
			t.Fatal("expected validation error, got nil")
		}
		if len(f.WriteEdgesCalls) != 0 {
			t.Errorf("WriteEdgesCalls: got %d, want 0 (all-or-nothing on validation failure)", len(f.WriteEdgesCalls))
		}
	})

	t.Run("injected WriteEdgesErr returned after valid batch", func(t *testing.T) {
		failedEdge := validEdge()
		batchErr := &batch.Result[ports.Edge]{
			Succeeded: nil,
			Failed: []batch.Failure[ports.Edge]{
				{
					Item: failedEdge,
					Err:  errors.New("edge write timeout"),
				},
			},
		}
		f := ports.NewFakeStorage()
		f.WriteEdgesErr = batchErr
		var sp ports.StoragePort = f
		err := sp.WriteEdges(ctx, []ports.Edge{validEdge()})
		if err == nil {
			t.Fatal("expected *batch.Result[Edge], got nil")
		}
		var bwe *batch.Result[ports.Edge]
		if !errors.As(err, &bwe) {
			t.Fatalf("err is not *batch.Result[Edge]: %v", err)
		}
		if len(bwe.Failed) != 1 {
			t.Errorf("Failed: got %d, want 1", len(bwe.Failed))
		}
	})
}

// TestFakeStorage_ReadNode verifies ReadNode always records the call, returns
// ReadNodeResult on success, and returns the configured error (including the
// ErrArtifactNotFound sentinel) on failure.
func TestFakeStorage_ReadNode(t *testing.T) {
	ctx := context.Background()
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

	t.Run("success returns ReadNodeResult", func(t *testing.T) {
		want := validCodeNode("github.com/example/repo")
		f := ports.NewFakeStorage()
		f.ReadNodeResult = want
		var sp ports.StoragePort = f
		got, err := sp.ReadNode(ctx, ref, "node-1")
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got.Core.ID != want.Core.ID {
			t.Errorf("node.Core.ID = %q, want %q", got.Core.ID, want.Core.ID)
		}
		if len(f.ReadNodeCalls) != 1 {
			t.Fatalf("ReadNodeCalls: got %d, want 1", len(f.ReadNodeCalls))
		}
		if f.ReadNodeCalls[0].ID != "node-1" {
			t.Errorf("ReadNodeCalls[0].ID = %q, want %q", f.ReadNodeCalls[0].ID, "node-1")
		}
	})

	t.Run("ErrArtifactNotFound sentinel returned and unwrappable", func(t *testing.T) {
		f := ports.NewFakeStorage()
		f.ReadNodeErr = ports.ErrArtifactNotFound
		var sp ports.StoragePort = f
		got, err := sp.ReadNode(ctx, ref, "missing-node")
		if !errors.Is(err, ports.ErrArtifactNotFound) {
			t.Fatalf("got err %v, want errors.Is(err, ErrArtifactNotFound) == true", err)
		}
		if got != (ports.Node{}) {
			t.Errorf("got non-zero Node on ErrArtifactNotFound: %+v", got)
		}
		// Call is still recorded even on error.
		if len(f.ReadNodeCalls) != 1 {
			t.Errorf("ReadNodeCalls: got %d, want 1", len(f.ReadNodeCalls))
		}
	})

	t.Run("injected non-sentinel error returned", func(t *testing.T) {
		sentinel := errors.New("storage unavailable")
		f := ports.NewFakeStorage()
		f.ReadNodeErr = sentinel
		var sp ports.StoragePort = f
		_, err := sp.ReadNode(ctx, ref, "node-1")
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
	})
}

// TestFakeStorage_ReadArtifact verifies ReadArtifact always records the call,
// returns ReadArtifactResult on success, and returns the configured error
// (including the ErrArtifactNotFound sentinel) on failure.
func TestFakeStorage_ReadArtifact(t *testing.T) {
	ctx := context.Background()
	ref := core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"}

	t.Run("success returns ReadArtifactResult and records call", func(t *testing.T) {
		want := ports.ArtifactMeta{
			SourceURL:   "https://github.com/example/repo",
			ContentHash: "deadbeef",
			Description: "test artifact",
		}
		f := ports.NewFakeStorage()
		f.ReadArtifactResult = want
		var sp ports.StoragePort = f
		got, err := sp.ReadArtifact(ctx, ref)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if got.SourceURL != want.SourceURL {
			t.Errorf("SourceURL = %q, want %q", got.SourceURL, want.SourceURL)
		}
		if got.ContentHash != want.ContentHash {
			t.Errorf("ContentHash = %q, want %q", got.ContentHash, want.ContentHash)
		}
		if len(f.ReadArtifactCalls) != 1 {
			t.Fatalf("ReadArtifactCalls: got %d, want 1", len(f.ReadArtifactCalls))
		}
		if f.ReadArtifactCalls[0].Ref != ref {
			t.Errorf("ReadArtifactCalls[0].Ref = %+v, want %+v", f.ReadArtifactCalls[0].Ref, ref)
		}
	})

	t.Run("ErrArtifactNotFound sentinel returned and unwrappable", func(t *testing.T) {
		f := ports.NewFakeStorage()
		f.ReadArtifactErr = ports.ErrArtifactNotFound
		var sp ports.StoragePort = f
		got, err := sp.ReadArtifact(ctx, ref)
		if !errors.Is(err, ports.ErrArtifactNotFound) {
			t.Fatalf("got err %v, want errors.Is(err, ErrArtifactNotFound) == true", err)
		}
		if got != (ports.ArtifactMeta{}) {
			t.Errorf("got non-zero ArtifactMeta on ErrArtifactNotFound: %+v", got)
		}
		// Call is still recorded even on error.
		if len(f.ReadArtifactCalls) != 1 {
			t.Errorf("ReadArtifactCalls: got %d, want 1", len(f.ReadArtifactCalls))
		}
	})

	t.Run("injected non-sentinel error returned and call recorded", func(t *testing.T) {
		sentinel := errors.New("storage unavailable")
		f := ports.NewFakeStorage()
		f.ReadArtifactErr = sentinel
		var sp ports.StoragePort = f
		got, err := sp.ReadArtifact(ctx, ref)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
		if got != (ports.ArtifactMeta{}) {
			t.Errorf("got non-zero ArtifactMeta on error: %+v", got)
		}
		// Call is still recorded even on error.
		if len(f.ReadArtifactCalls) != 1 {
			t.Errorf("ReadArtifactCalls: got %d, want 1", len(f.ReadArtifactCalls))
		}
	})

	t.Run("call recording captures correct ref", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		altRef := core.ArtifactRef{ArtifactID: "github.com/other/repo", Branch: "dev"}
		_, _ = sp.ReadArtifact(ctx, ref)
		_, _ = sp.ReadArtifact(ctx, altRef)
		if len(f.ReadArtifactCalls) != 2 {
			t.Fatalf("ReadArtifactCalls: got %d, want 2", len(f.ReadArtifactCalls))
		}
		if f.ReadArtifactCalls[0].Ref != ref {
			t.Errorf("ReadArtifactCalls[0].Ref = %+v, want %+v", f.ReadArtifactCalls[0].Ref, ref)
		}
		if f.ReadArtifactCalls[1].Ref != altRef {
			t.Errorf("ReadArtifactCalls[1].Ref = %+v, want %+v", f.ReadArtifactCalls[1].Ref, altRef)
		}
	})
}

// TestFakeStorage_QueryNodes verifies QueryNodes records the query and returns
// configured results or errors.
func TestFakeStorage_QueryNodes(t *testing.T) {
	ctx := context.Background()

	t.Run("success returns QueryNodesResult and records query", func(t *testing.T) {
		want := []ports.Node{
			validCodeNode("github.com/example/repo"),
			validDocNode("github.com/example/repo"),
		}
		f := ports.NewFakeStorage()
		f.QueryNodesResult = want
		var sp ports.StoragePort = f
		q := ports.NodeQuery{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
			Kind:        "code.Block",
			Limit:       10,
		}
		got, err := sp.QueryNodes(ctx, q)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(got) != len(want) {
			t.Fatalf("got %d nodes, want %d", len(got), len(want))
		}
		if len(f.QueryNodesCalls) != 1 {
			t.Fatalf("QueryNodesCalls: got %d, want 1", len(f.QueryNodesCalls))
		}
		if f.QueryNodesCalls[0].Kind != q.Kind {
			t.Errorf("QueryNodesCalls[0].Kind = %q, want %q", f.QueryNodesCalls[0].Kind, q.Kind)
		}
		if f.QueryNodesCalls[0].Limit != q.Limit {
			t.Errorf("QueryNodesCalls[0].Limit = %d, want %d", f.QueryNodesCalls[0].Limit, q.Limit)
		}
	})

	t.Run("injected error returned and query still recorded", func(t *testing.T) {
		sentinel := errors.New("query failed")
		f := ports.NewFakeStorage()
		f.QueryNodesErr = sentinel
		var sp ports.StoragePort = f
		q := ports.NodeQuery{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
		}
		got, err := sp.QueryNodes(ctx, q)
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
		if got != nil {
			t.Errorf("got non-nil result on error: %v", got)
		}
		if len(f.QueryNodesCalls) != 1 {
			t.Errorf("QueryNodesCalls: got %d, want 1 (query should be recorded even on error)", len(f.QueryNodesCalls))
		}
	})
}

// TestFakeStorage_QueryEdges verifies QueryEdges records the query and returns
// the configured result or error verbatim — exercising the edge-read symmetric
// twin of QueryNodes per SPEC §2.10. Filtering by SourceNodeID / TargetNodeID /
// RelationKind is a storage semantic exercised by the DGraph integration tests
// (TestQueryEdges_* in internal/adapters/storage/dgraph), not this double.
func TestFakeStorage_QueryEdges(t *testing.T) {
	ctx := context.Background()

	t.Run("success returns QueryEdgesResult and records query", func(t *testing.T) {
		want := []ports.Edge{validEdge()}
		f := ports.NewFakeStorage()
		f.QueryEdgesResult = want
		var sp ports.StoragePort = f
		q := ports.EdgeQuery{
			ArtifactRef:  core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
			SourceNodeID: "node-1",
			RelationKind: "implements",
			Limit:        5,
		}
		got, err := sp.QueryEdges(ctx, q)
		if err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(got) != len(want) {
			t.Fatalf("got %d edges, want %d", len(got), len(want))
		}
		if len(f.QueryEdgesCalls) != 1 {
			t.Fatalf("QueryEdgesCalls: got %d, want 1", len(f.QueryEdgesCalls))
		}
		if f.QueryEdgesCalls[0].SourceNodeID != q.SourceNodeID {
			t.Errorf("recorded SourceNodeID = %q, want %q", f.QueryEdgesCalls[0].SourceNodeID, q.SourceNodeID)
		}
		if f.QueryEdgesCalls[0].RelationKind != q.RelationKind {
			t.Errorf("recorded RelationKind = %q, want %q", f.QueryEdgesCalls[0].RelationKind, q.RelationKind)
		}
		if f.QueryEdgesCalls[0].Limit != q.Limit {
			t.Errorf("recorded Limit = %d, want %d", f.QueryEdgesCalls[0].Limit, q.Limit)
		}
	})

	t.Run("injected error returned and query still recorded", func(t *testing.T) {
		sentinel := errors.New("edge query failed")
		f := ports.NewFakeStorage()
		f.QueryEdgesErr = sentinel
		var sp ports.StoragePort = f
		got, err := sp.QueryEdges(ctx, ports.EdgeQuery{
			ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
		})
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
		if got != nil {
			t.Errorf("got non-nil result on error: %v", got)
		}
		if len(f.QueryEdgesCalls) != 1 {
			t.Errorf("QueryEdgesCalls: got %d, want 1 (recorded even on error)", len(f.QueryEdgesCalls))
		}
	})
}

// TestFakeStorage_QueryEdgesSeq verifies the positional per-call sequence
// behaviour of FakeStorage.QueryEdgesSeq. Each call consumes the next preset
// in order; once the sequence is exhausted the fallback QueryEdgesResult is
// returned. No branching on EdgeQuery fields is applied — purely positional.
func TestFakeStorage_QueryEdgesSeq(t *testing.T) {
	ctx := context.Background()

	e0 := validEdge() // first preset
	e1 := validEdge() // second preset — distinct SourceNodeID for clarity
	e1.SourceNodeID = "node-3"
	e1.TargetNodeID = "node-4"
	fallback := validEdge()
	fallback.SourceNodeID = "node-fallback"
	fallback.TargetNodeID = "node-fallback-target"

	cases := []struct {
		name        string
		seq         [][]ports.Edge
		fallback    []ports.Edge
		callCount   int
		wantPerCall [][]ports.Edge // expected result per call in order
	}{
		{
			name:      "two presets consumed in order then fallback",
			seq:       [][]ports.Edge{{e0}, {e1}},
			fallback:  []ports.Edge{fallback},
			callCount: 3,
			wantPerCall: [][]ports.Edge{
				{e0},
				{e1},
				{fallback},
			},
		},
		{
			name:      "single preset consumed then fallback",
			seq:       [][]ports.Edge{{e0}},
			fallback:  []ports.Edge{e1},
			callCount: 2,
			wantPerCall: [][]ports.Edge{
				{e0},
				{e1},
			},
		},
		{
			name:      "nil seq always returns fallback",
			seq:       nil,
			fallback:  []ports.Edge{fallback},
			callCount: 2,
			wantPerCall: [][]ports.Edge{
				{fallback},
				{fallback},
			},
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := ports.NewFakeStorage()
			f.QueryEdgesSeq = tc.seq
			f.QueryEdgesResult = tc.fallback
			var sp ports.StoragePort = f

			for i := 0; i < tc.callCount; i++ {
				got, err := sp.QueryEdges(ctx, ports.EdgeQuery{
					ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo", Branch: "main"},
				})
				if err != nil {
					t.Fatalf("call %d: unexpected error: %v", i, err)
				}
				want := tc.wantPerCall[i]
				if len(got) != len(want) {
					t.Errorf("call %d: got %d edges, want %d", i, len(got), len(want))
					continue
				}
				for j, e := range got {
					if e.SourceNodeID != want[j].SourceNodeID {
						t.Errorf("call %d, edge %d: SourceNodeID = %q, want %q", i, j, e.SourceNodeID, want[j].SourceNodeID)
					}
				}
			}
			// Verify all calls were recorded.
			if len(f.QueryEdgesCalls) != tc.callCount {
				t.Errorf("QueryEdgesCalls: got %d, want %d", len(f.QueryEdgesCalls), tc.callCount)
			}
		})
	}
}

// TestFakeStorage_Close verifies Close increments CloseCalled and returns
// the configured error.
func TestFakeStorage_Close(t *testing.T) {
	t.Run("success increments CloseCalled", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		if err := sp.Close(); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if f.CloseCalled != 1 {
			t.Errorf("CloseCalled = %d, want 1", f.CloseCalled)
		}
		// Second call.
		if err := sp.Close(); err != nil {
			t.Fatalf("unexpected error on second call: %v", err)
		}
		if f.CloseCalled != 2 {
			t.Errorf("CloseCalled = %d, want 2", f.CloseCalled)
		}
	})

	t.Run("injected error returned", func(t *testing.T) {
		sentinel := errors.New("close failed")
		f := ports.NewFakeStorage()
		f.CloseErr = sentinel
		var sp ports.StoragePort = f
		err := sp.Close()
		if !errors.Is(err, sentinel) {
			t.Fatalf("got err %v, want %v", err, sentinel)
		}
		if f.CloseCalled != 1 {
			t.Errorf("CloseCalled = %d, want 1", f.CloseCalled)
		}
	})
}

// TestFakeStorage_NodeCore_LocatorFields verifies the Position, FilePath,
// RegionHash, FileRawHash, and FileNormHash fields are captured correctly
// by FakeStorage and accessible post-validation per SPEC §6.7.5.
func TestFakeStorage_NodeCore_LocatorFields(t *testing.T) {
	ctx := context.Background()

	t.Run("locator fields captured in WriteNode with Position set", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		node := ports.Node{
			Core: ports.NodeCore{
				ID:          "node-with-pos",
				ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
				Kind:        "code.Block",
				Position: &core.Position{
					StartByte: 100,
					EndByte:   150,
					StartLine: 5,
					EndLine:   7,
					StartCol:  0,
					EndCol:    10,
				},
				FilePath:     "src/main.go",
				RegionHash:   "abc123xyz",
				FileRawHash:  "raw-hash-xyz",
				FileNormHash: "norm-hash-xyz",
			},
			CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
		}
		if err := sp.WriteNode(ctx, node); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.WriteNodeCalls) != 1 {
			t.Fatalf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
		}
		recorded := f.WriteNodeCalls[0]
		if recorded.Core.Position == nil {
			t.Error("Position is nil, want non-nil")
		} else {
			if recorded.Core.Position.StartByte != 100 {
				t.Errorf("StartByte = %d, want 100", recorded.Core.Position.StartByte)
			}
			if recorded.Core.Position.EndByte != 150 {
				t.Errorf("EndByte = %d, want 150", recorded.Core.Position.EndByte)
			}
		}
		if recorded.Core.FilePath != "src/main.go" {
			t.Errorf("FilePath = %q, want %q", recorded.Core.FilePath, "src/main.go")
		}
		if recorded.Core.RegionHash != "abc123xyz" {
			t.Errorf("RegionHash = %q, want %q", recorded.Core.RegionHash, "abc123xyz")
		}
		if recorded.Core.FileRawHash != "raw-hash-xyz" {
			t.Errorf("FileRawHash = %q, want %q", recorded.Core.FileRawHash, "raw-hash-xyz")
		}
		if recorded.Core.FileNormHash != "norm-hash-xyz" {
			t.Errorf("FileNormHash = %q, want %q", recorded.Core.FileNormHash, "norm-hash-xyz")
		}
	})

	t.Run("locator fields with nil Position", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		node := ports.Node{
			Core: ports.NodeCore{
				ID:           "node-no-pos",
				ArtifactRef:  core.ArtifactRef{ArtifactID: "github.com/example/repo"},
				Kind:         "concept.Concept",
				Position:     nil,
				FilePath:     "",
				RegionHash:   "",
				FileRawHash:  "",
				FileNormHash: "",
			},
			ConceptExt: &ports.ConceptNodeExt{Slug: "design-pattern"},
		}
		if err := sp.WriteNode(ctx, node); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.WriteNodeCalls) != 1 {
			t.Fatalf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
		}
		recorded := f.WriteNodeCalls[0]
		if recorded.Core.Position != nil {
			t.Errorf("Position = %+v, want nil", recorded.Core.Position)
		}
		if recorded.Core.FilePath != "" {
			t.Errorf("FilePath = %q, want empty", recorded.Core.FilePath)
		}
	})
}

// TestFakeStorage_CodeNodeExt_SignatureAndVisibility verifies that CodeNodeExt
// Signature and Visibility fields are captured correctly by FakeStorage and
// round-trip through WriteNode+ReadNode unchanged per droplet_20_3.
func TestFakeStorage_CodeNodeExt_SignatureAndVisibility(t *testing.T) {
	ctx := context.Background()

	t.Run("CodeNodeExt Signature and Visibility carry through WriteNode", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		node := ports.Node{
			Core: ports.NodeCore{
				ID:          "func-node-1",
				ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
				Kind:        "code.Block",
				Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
				Content:     "func Foo(x int) (int, error) {}",
				CreatedAt:   time.Now(),
				UpdatedAt:   time.Now(),
			},
			CodeExt: &ports.CodeNodeExt{
				PackageImportPath: "github.com/example/pkg",
				LanguageID:        "go",
				Signature:         "func Foo(x int) (int, error)",
				Visibility:        "public",
			},
		}
		if err := sp.WriteNode(ctx, node); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.WriteNodeCalls) != 1 {
			t.Fatalf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
		}
		recorded := f.WriteNodeCalls[0]
		if recorded.CodeExt == nil {
			t.Fatal("recorded.CodeExt is nil, want non-nil")
		}
		if recorded.CodeExt.Signature != "func Foo(x int) (int, error)" {
			t.Errorf("Signature = %q, want %q", recorded.CodeExt.Signature, "func Foo(x int) (int, error)")
		}
		if recorded.CodeExt.Visibility != "public" {
			t.Errorf("Visibility = %q, want %q", recorded.CodeExt.Visibility, "public")
		}
	})

	t.Run("empty Signature and Visibility are accepted (adapter-populated later)", func(t *testing.T) {
		f := ports.NewFakeStorage()
		var sp ports.StoragePort = f
		node := ports.Node{
			Core: ports.NodeCore{
				ID:          "func-node-2",
				ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
				Kind:        "code.Block",
				Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
				Content:     "func Bar() {}",
				CreatedAt:   time.Now(),
				UpdatedAt:   time.Now(),
			},
			CodeExt: &ports.CodeNodeExt{
				PackageImportPath: "github.com/example/pkg",
				LanguageID:        "go",
				// Signature and Visibility left empty — valid per spec.
				Signature:  "",
				Visibility: "",
			},
		}
		if err := sp.WriteNode(ctx, node); err != nil {
			t.Fatalf("unexpected error: %v", err)
		}
		if len(f.WriteNodeCalls) != 1 {
			t.Fatalf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
		}
		recorded := f.WriteNodeCalls[0]
		if recorded.CodeExt == nil {
			t.Fatal("recorded.CodeExt is nil, want non-nil")
		}
		if recorded.CodeExt.Signature != "" {
			t.Errorf("Signature = %q, want empty", recorded.CodeExt.Signature)
		}
		if recorded.CodeExt.Visibility != "" {
			t.Errorf("Visibility = %q, want empty", recorded.CodeExt.Visibility)
		}
	})

	t.Run("Visibility enum values all accepted", func(t *testing.T) {
		validVisibilities := []string{"public", "private", "protected", "internal", "package", "unknown"}
		for _, vis := range validVisibilities {
			t.Run(vis, func(t *testing.T) {
				f := ports.NewFakeStorage()
				var sp ports.StoragePort = f
				node := ports.Node{
					Core: ports.NodeCore{
						ID:          "enum-test-" + vis,
						ArtifactRef: core.ArtifactRef{ArtifactID: "github.com/example/repo"},
						Kind:        "code.Block",
						Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
						Content:     "func Test() {}",
						CreatedAt:   time.Now(),
						UpdatedAt:   time.Now(),
					},
					CodeExt: &ports.CodeNodeExt{
						PackageImportPath: "github.com/example/pkg",
						LanguageID:        "go",
						Signature:         "func Test()",
						Visibility:        vis,
					},
				}
				if err := sp.WriteNode(ctx, node); err != nil {
					t.Fatalf("unexpected error: %v", err)
				}
				if len(f.WriteNodeCalls) != 1 {
					t.Fatalf("WriteNodeCalls: got %d, want 1", len(f.WriteNodeCalls))
				}
				recorded := f.WriteNodeCalls[0]
				if recorded.CodeExt.Visibility != vis {
					t.Errorf("Visibility = %q, want %q", recorded.CodeExt.Visibility, vis)
				}
			})
		}
	})
}

// TestConfidenceTier verifies the ConfidenceTier string type and its three
// defined constants (EXTRACTED, INFERRED, AMBIGUOUS) per SPEC §4.1 + §6.7.8.
// These constants classify edge-derivation tiers for trust filtering and
// confidence evaluation.
func TestConfidenceTier(t *testing.T) {
	cases := []struct {
		name    string
		tier    ports.ConfidenceTier
		wantVal string
		wantOK  bool
	}{
		{
			name:    "EXTRACTED constant has expected string value",
			tier:    ports.EXTRACTED,
			wantVal: "EXTRACTED",
			wantOK:  true,
		},
		{
			name:    "INFERRED constant has expected string value",
			tier:    ports.INFERRED,
			wantVal: "INFERRED",
			wantOK:  true,
		},
		{
			name:    "AMBIGUOUS constant has expected string value",
			tier:    ports.AMBIGUOUS,
			wantVal: "AMBIGUOUS",
			wantOK:  true,
		},
		{
			name:    "empty string is not a valid tier",
			tier:    "",
			wantVal: "",
			wantOK:  false,
		},
		{
			name:    "unknown string is not a valid tier",
			tier:    ports.ConfidenceTier("UNKNOWN"),
			wantVal: "UNKNOWN",
			wantOK:  false,
		},
		{
			name:    "lowercase 'extracted' is not a valid tier (case-sensitive)",
			tier:    ports.ConfidenceTier("extracted"),
			wantVal: "extracted",
			wantOK:  false,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			// Verify string value.
			if string(tc.tier) != tc.wantVal {
				t.Errorf("string value = %q, want %q", string(tc.tier), tc.wantVal)
			}

			// Verify IsValid() result.
			ok := tc.tier.IsValid()
			if ok != tc.wantOK {
				t.Errorf("IsValid() = %v, want %v", ok, tc.wantOK)
			}
		})
	}
}

// TestConfidenceTier_IsValid verifies IsValid() method covering all three
// valid tiers and various invalid inputs.
func TestConfidenceTier_IsValid(t *testing.T) {
	cases := []struct {
		name  string
		tier  ports.ConfidenceTier
		valid bool
	}{
		{"EXTRACTED valid", ports.EXTRACTED, true},
		{"INFERRED valid", ports.INFERRED, true},
		{"AMBIGUOUS valid", ports.AMBIGUOUS, true},
		{"empty invalid", "", false},
		{"whitespace invalid", " ", false},
		{"unknown_value invalid", ports.ConfidenceTier("unknown"), false},
		{"partial_match_EXTRACT_invalid", ports.ConfidenceTier("EXTRACT"), false},
		{"partial_match_INFERR_invalid", ports.ConfidenceTier("INFERR"), false},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			if tc.tier.IsValid() != tc.valid {
				t.Errorf("IsValid() = %v, want %v", tc.tier.IsValid(), tc.valid)
			}
		})
	}
}

// TestConfidenceTier_ZeroValue verifies that the zero value of ConfidenceTier
// (empty string) correctly fails IsValid() per fail-loud discipline.
func TestConfidenceTier_ZeroValue(t *testing.T) {
	var zero ports.ConfidenceTier
	if zero.IsValid() {
		t.Errorf("zero ConfidenceTier.IsValid() = true, want false (empty string is invalid)")
	}
	if string(zero) != "" {
		t.Errorf("string(zero) = %q, want empty", string(zero))
	}
}

// TestEdgeProvenance verifies the EdgeProvenance struct carries provenance
// metadata for INFERRED edges per SPEC §4.1 + §6.7.8.
func TestEdgeProvenance(t *testing.T) {
	prov := ports.EdgeProvenance{
		SourceFile:   "config.yaml",
		SourceRegion: "0-150",
	}

	if prov.SourceFile != "config.yaml" {
		t.Errorf("SourceFile = %q, want %q", prov.SourceFile, "config.yaml")
	}
	if prov.SourceRegion != "0-150" {
		t.Errorf("SourceRegion = %q, want %q", prov.SourceRegion, "0-150")
	}
}

// TestEdgeProvenance_ZeroValue verifies that the zero value of EdgeProvenance
// has empty SourceFile and SourceRegion.
func TestEdgeProvenance_ZeroValue(t *testing.T) {
	var zero ports.EdgeProvenance
	if zero.SourceFile != "" {
		t.Errorf("zero.SourceFile = %q, want empty", zero.SourceFile)
	}
	if zero.SourceRegion != "" {
		t.Errorf("zero.SourceRegion = %q, want empty", zero.SourceRegion)
	}
}

// TestFakeStorage_BatchResult verifies the canonical *batch.Result payload
// returned by WriteNodes / WriteEdges per SPEC §2.10 reports counts
// correctly and exposes Succeeded / Failed via errors.As.
func TestFakeStorage_BatchResult(t *testing.T) {
	t.Run("Error() reports correct counts", func(t *testing.T) {
		bwe := &batch.Result[ports.Node]{
			Succeeded: []ports.Node{
				validCodeNode("repo-1"),
				validCodeNode("repo-2"),
			},
			Failed: []batch.Failure[ports.Node]{
				{Item: validDocNode("repo-3"), Err: errors.New("fail-1")},
			},
		}
		got := bwe.Error()
		want := "batch: 1/3 items failed"
		if got != want {
			t.Errorf("Error() = %q, want %q", got, want)
		}
	})

	t.Run("errors.As extracts *batch.Result[Node] from error interface", func(t *testing.T) {
		bwe := &batch.Result[ports.Node]{
			Succeeded: []ports.Node{validCodeNode("repo-1")},
			Failed: []batch.Failure[ports.Node]{
				{Item: validDocNode("repo-2"), Err: errors.New("fail")},
			},
		}
		// Simulate what WriteNodes returns.
		var err error = bwe
		var extracted *batch.Result[ports.Node]
		if !errors.As(err, &extracted) {
			t.Fatal("errors.As could not extract *batch.Result[Node]")
		}
		if len(extracted.Succeeded) != 1 {
			t.Errorf("Succeeded: got %d, want 1", len(extracted.Succeeded))
		}
		if len(extracted.Failed) != 1 {
			t.Errorf("Failed: got %d, want 1", len(extracted.Failed))
		}
		if extracted.Failed[0].Err == nil {
			t.Error("Failed[0].Err is nil, want non-nil")
		}
	})

	t.Run("total failure empty Succeeded zero succeeded count", func(t *testing.T) {
		bwe := &batch.Result[ports.Node]{
			Succeeded: nil,
			Failed: []batch.Failure[ports.Node]{
				{Item: validCodeNode("repo-1"), Err: errors.New("fail-a")},
				{Item: validDocNode("repo-2"), Err: errors.New("fail-b")},
			},
		}
		got := bwe.Error()
		want := "batch: 2/2 items failed"
		if got != want {
			t.Errorf("Error() = %q, want %q", got, want)
		}
	})
}
