package main

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// TestSearchResultDTOFromNode_FieldMapping verifies that searchResultDTOFromNode
// maps all ports.Node fields to SearchResultDTO correctly, including the
// Source field synthesized as "ArtifactID@Branch".
func TestSearchResultDTOFromNode_FieldMapping(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"}
	node := ports.Node{
		Core: ports.NodeCore{
			ID:          "internal/ports.StoragePort",
			ArtifactRef: ref,
			Kind:        "code.Interface",
			Summary:     "StoragePort is the hexagonal boundary.",
		},
		CodeExt: &ports.CodeNodeExt{LanguageID: "go"},
	}

	dto := searchResultDTOFromNode(node)

	if dto.Id != "internal/ports.StoragePort" {
		t.Errorf("Id: expected %q, got %q", "internal/ports.StoragePort", dto.Id)
	}
	if dto.Title != "internal/ports.StoragePort" {
		t.Errorf("Title: expected %q, got %q", "internal/ports.StoragePort", dto.Title)
	}
	if dto.Source != "github.com/evanmschultz/hylla@main" {
		t.Errorf("Source: expected %q, got %q", "github.com/evanmschultz/hylla@main", dto.Source)
	}
	if dto.Kind != "code.Interface" {
		t.Errorf("Kind: expected %q, got %q", "code.Interface", dto.Kind)
	}
	if dto.Score != 1.0 {
		t.Errorf("Score: expected 1.0, got %f", dto.Score)
	}
	if dto.Summary != "StoragePort is the hexagonal boundary." {
		t.Errorf("Summary: expected %q, got %q", "StoragePort is the hexagonal boundary.", dto.Summary)
	}
}

// TestSearchResultDTOFromNode_EmptyBranch verifies that a node with no Branch
// in its ArtifactRef produces a Source of just the ArtifactID (no trailing @).
func TestSearchResultDTOFromNode_EmptyBranch(t *testing.T) {
	ref := core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: ""}
	node := ports.Node{
		Core: ports.NodeCore{
			ID:          "README.md",
			ArtifactRef: ref,
			Kind:        "doc.File",
		},
		DocExt: &ports.DocNodeExt{},
	}

	dto := searchResultDTOFromNode(node)

	if dto.Source != "github.com/evanmschultz/hylla" {
		t.Errorf("Source: expected %q (no @), got %q", "github.com/evanmschultz/hylla", dto.Source)
	}
}
