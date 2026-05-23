package ports_test

import (
	"errors"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// validDocumentNode returns a well-formed doc.Document Node for use in
// DocParseResult tests. It exercises the DocNodeExt composition contract.
func validDocumentNode(artifactID string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          "doc-root-1",
			ArtifactRef: core.ArtifactRef{ArtifactID: artifactID},
			Kind:        "doc.Document",
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Content:     "# README\nOverview of the project.",
			Language:    "en",
			CreatedAt:   time.Now(),
			UpdatedAt:   time.Now(),
		},
		DocExt: &ports.DocNodeExt{
			URI:          "file:///README.md",
			HeadingLevel: 0,
		},
	}
}

// validSectionNode returns a well-formed doc.Section Node for use in
// DocParseResult tests. Heading level 2 mirrors the existing storage_test.go
// pattern for a "## Overview" section.
func validSectionNode(artifactID string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          "doc-section-1",
			ArtifactRef: core.ArtifactRef{ArtifactID: artifactID},
			Kind:        "doc.Section",
			Version:     core.Version{Start: 1, End: core.OpenVersionEnd},
			Content:     "## Installation",
			Language:    "en",
			CreatedAt:   time.Now(),
			UpdatedAt:   time.Now(),
		},
		DocExt: &ports.DocNodeExt{
			URI:          "file:///README.md",
			HeadingLevel: 2,
		},
	}
}

// TestDocReferenceCandidate_Validate covers the full DocReferenceCandidate
// validation matrix:
//
//   - empty Kind → error
//   - empty SourceNodeID → error
//   - all evidence axes empty → error
//   - valid candidate with TargetHint → nil
//   - valid candidate with AnchorText only → nil
//   - valid candidate with SelectorText only → nil
//   - valid candidate with ImportPath only → nil
func TestDocReferenceCandidate_Validate(t *testing.T) {
	cases := []struct {
		name      string
		candidate ports.DocReferenceCandidate
		wantErr   bool
	}{
		{
			name: "valid_relative_path_with_target_hint",
			candidate: ports.DocReferenceCandidate{
				Kind:         ports.DocRefRelativePath,
				SourceNodeID: "doc-root-1",
				TargetHint:   "../contributing.md",
			},
			wantErr: false,
		},
		{
			name: "valid_fragment_anchor_with_anchor_text",
			candidate: ports.DocReferenceCandidate{
				Kind:         ports.DocRefFragmentAnchor,
				SourceNodeID: "doc-section-1",
				AnchorText:   "installation",
			},
			wantErr: false,
		},
		{
			name: "valid_selector_with_selector_text",
			candidate: ports.DocReferenceCandidate{
				Kind:         ports.DocRefSelector,
				SourceNodeID: "doc-root-1",
				SelectorText: ".highlight",
			},
			wantErr: false,
		},
		{
			name: "valid_import_url_with_import_path",
			candidate: ports.DocReferenceCandidate{
				Kind:         ports.DocRefImportURL,
				SourceNodeID: "doc-root-1",
				ImportPath:   "@hylla/stil/tokens.css",
			},
			wantErr: false,
		},
		{
			// fail-loud: Kind empty.
			name: "empty_kind_rejected",
			candidate: ports.DocReferenceCandidate{
				Kind:         "",
				SourceNodeID: "doc-root-1",
				TargetHint:   "../something.md",
			},
			wantErr: true,
		},
		{
			// fail-loud: SourceNodeID empty.
			name: "empty_source_node_id_rejected",
			candidate: ports.DocReferenceCandidate{
				Kind:         ports.DocRefRelativePath,
				SourceNodeID: "",
				TargetHint:   "../something.md",
			},
			wantErr: true,
		},
		{
			// fail-loud: no evidence axis set.
			name: "no_evidence_axis_rejected",
			candidate: ports.DocReferenceCandidate{
				Kind:         ports.DocRefSymbolMention,
				SourceNodeID: "doc-section-1",
				// TargetHint, AnchorText, SelectorText, ImportPath all empty.
			},
			wantErr: true,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			err := tc.candidate.Validate()
			if tc.wantErr {
				if err == nil {
					t.Fatal("expected Validate error, got nil")
				}
			} else {
				if err != nil {
					t.Fatalf("unexpected Validate error: %v", err)
				}
			}
		})
	}
}

// TestDocParseResult_Validate covers the full DocParseResult validation matrix:
//
//   - empty result (no nodes, no candidates) → nil
//   - single valid doc.Document node → nil
//   - single valid doc.Section node → nil
//   - invalid node (DocExt nil) → error wrapping NodeCore.Validate failure
//   - invalid candidate (empty SourceNodeID) → error wrapping Candidate.Validate failure
//   - happy-path mixed result (doc.Document + doc.Section + valid candidates) → nil
//   - error wraps with correct candidate index
func TestDocParseResult_Validate(t *testing.T) {
	const artifactID = "github.com/example/repo"

	cases := []struct {
		name    string
		result  ports.DocParseResult
		wantErr bool
	}{
		{
			name:    "empty_result_passes",
			result:  ports.DocParseResult{},
			wantErr: false,
		},
		{
			name: "single_valid_doc_document_passes",
			result: ports.DocParseResult{
				Nodes: []ports.Node{
					validDocumentNode(artifactID),
				},
			},
			wantErr: false,
		},
		{
			name: "single_valid_doc_section_passes",
			result: ports.DocParseResult{
				Nodes: []ports.Node{
					validSectionNode(artifactID),
				},
			},
			wantErr: false,
		},
		{
			// NodeCore.Validate: doc.* with DocExt nil — must fail.
			name: "invalid_node_doc_ext_nil_fails",
			result: ports.DocParseResult{
				Nodes: []ports.Node{
					{
						Core: ports.NodeCore{
							ID:          "bad-node",
							ArtifactRef: core.ArtifactRef{ArtifactID: artifactID},
							Kind:        "doc.Section",
						},
						DocExt: nil, // invalid — must fail NodeCore.Validate
					},
				},
			},
			wantErr: true,
		},
		{
			// DocReferenceCandidate.Validate: empty SourceNodeID — must fail.
			name: "invalid_candidate_empty_source_node_fails",
			result: ports.DocParseResult{
				Nodes: []ports.Node{
					validDocumentNode(artifactID),
				},
				Candidates: []ports.DocReferenceCandidate{
					{
						Kind:         ports.DocRefRelativePath,
						SourceNodeID: "", // invalid
						TargetHint:   "../contributing.md",
					},
				},
			},
			wantErr: true,
		},
		{
			// DocReferenceCandidate.Validate: all evidence axes empty — must fail.
			name: "invalid_candidate_no_evidence_axis_fails",
			result: ports.DocParseResult{
				Nodes: []ports.Node{
					validSectionNode(artifactID),
				},
				Candidates: []ports.DocReferenceCandidate{
					{
						Kind:         ports.DocRefFencedCode,
						SourceNodeID: "doc-section-1",
						// No evidence axis — must fail.
					},
				},
			},
			wantErr: true,
		},
		{
			// Happy-path mixed result: doc.Document + doc.Section + multiple
			// valid candidates covering different reference kinds.
			name: "happy_path_mixed_result_passes",
			result: ports.DocParseResult{
				Nodes: []ports.Node{
					validDocumentNode(artifactID),
					validSectionNode(artifactID),
				},
				Candidates: []ports.DocReferenceCandidate{
					{
						Kind:         ports.DocRefRelativePath,
						SourceNodeID: "doc-root-1",
						TargetHint:   "../CONTRIBUTING.md",
					},
					{
						Kind:         ports.DocRefFragmentAnchor,
						SourceNodeID: "doc-section-1",
						AnchorText:   "installation",
					},
					{
						Kind:         ports.DocRefImportURL,
						SourceNodeID: "doc-root-1",
						ImportPath:   "github.com/evanmschultz/hylla/internal/core",
					},
				},
			},
			wantErr: false,
		},
		{
			// Second candidate is invalid; first is valid. Error must reference
			// candidate index 1.
			name: "second_candidate_invalid_error_references_index_1",
			result: ports.DocParseResult{
				Nodes: []ports.Node{
					validDocumentNode(artifactID),
				},
				Candidates: []ports.DocReferenceCandidate{
					{
						Kind:         ports.DocRefRelativePath,
						SourceNodeID: "doc-root-1",
						TargetHint:   "../something.md",
					},
					{
						Kind:         ports.DocRefSymbolMention,
						SourceNodeID: "", // invalid — empty SourceNodeID
						TargetHint:   "SomeType",
					},
				},
			},
			wantErr: true,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			err := tc.result.Validate()
			if tc.wantErr {
				if err == nil {
					t.Fatal("expected Validate error, got nil")
				}
			} else {
				if err != nil {
					t.Fatalf("unexpected Validate error: %v", err)
				}
			}
		})
	}
}

// TestDocParseResult_Validate_ErrorWrapping verifies that Validate errors
// carry enough context to identify the failing element. The error must be
// unwrappable via errors.Is / errors.As for the sentinel, but we verify
// message content as the observable contract.
func TestDocParseResult_Validate_ErrorWrapping(t *testing.T) {
	const artifactID = "github.com/example/repo"

	t.Run("node_error_is_wrapped_with_index", func(t *testing.T) {
		result := ports.DocParseResult{
			Nodes: []ports.Node{
				validDocumentNode(artifactID),
				// Second node has no DocExt — will fail at index 1.
				{
					Core: ports.NodeCore{
						ID:          "bad-node",
						ArtifactRef: core.ArtifactRef{ArtifactID: artifactID},
						Kind:        "doc.Document",
					},
				},
			},
		}
		err := result.Validate()
		if err == nil {
			t.Fatal("expected error, got nil")
		}
		// Error message must include "node[1]" so callers can identify the
		// failing element.
		msg := err.Error()
		if !containsSubstring(msg, "node[1]") {
			t.Errorf("error message %q does not contain %q", msg, "node[1]")
		}
	})

	t.Run("candidate_error_is_wrapped_with_index", func(t *testing.T) {
		result := ports.DocParseResult{
			Nodes: []ports.Node{validDocumentNode(artifactID)},
			Candidates: []ports.DocReferenceCandidate{
				{
					Kind:         ports.DocRefRelativePath,
					SourceNodeID: "doc-root-1",
					TargetHint:   "../ok.md",
				},
				{
					// Index 1: invalid — no evidence axis.
					Kind:         ports.DocRefSelector,
					SourceNodeID: "doc-root-1",
				},
			},
		}
		err := result.Validate()
		if err == nil {
			t.Fatal("expected error, got nil")
		}
		msg := err.Error()
		if !containsSubstring(msg, "candidate[1]") {
			t.Errorf("error message %q does not contain %q", msg, "candidate[1]")
		}
		// The underlying Validate error must be unwrappable.
		if errors.Unwrap(err) == nil {
			t.Error("error is not unwrappable — wrapping invariant violated")
		}
	})
}

// containsSubstring is a local helper to avoid importing strings just for
// string containment checks in test assertions.
func containsSubstring(s, sub string) bool {
	if len(sub) == 0 {
		return true
	}
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return true
		}
	}
	return false
}
