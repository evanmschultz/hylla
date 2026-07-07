package bage

import (
	"context"
	"testing"

	"github.com/hylla-io/bage/pkg/bage"
)

func TestPositionFromNode_ByteMapping(t *testing.T) {
	// Test that byte offsets map unchanged from Node to Position.
	source := "package main"
	parser := bage.NewParser()
	tree, err := parser.Parse(context.Background(), bage.LangGo, []byte(source))
	if err != nil {
		t.Fatalf("failed to parse: %v", err)
	}
	defer tree.Close()

	if tree.Root == nil {
		t.Fatal("tree.Root is nil")
	}

	node := tree.Root
	pos := positionFromNode(*node)

	if pos.StartByte != node.StartByte {
		t.Errorf("StartByte: got %d, want %d (unchanged)", pos.StartByte, node.StartByte)
	}
	if pos.EndByte != node.EndByte {
		t.Errorf("EndByte: got %d, want %d (unchanged)", pos.EndByte, node.EndByte)
	}
}

func TestPositionFromNode_RowToLineConversion(t *testing.T) {
	// Test that row (0-based) → line (1-based) conversion is applied.
	source := "package main"
	parser := bage.NewParser()
	tree, err := parser.Parse(context.Background(), bage.LangGo, []byte(source))
	if err != nil {
		t.Fatalf("failed to parse: %v", err)
	}
	defer tree.Close()

	if tree.Root == nil {
		t.Fatal("tree.Root is nil")
	}

	node := tree.Root
	pos := positionFromNode(*node)

	expectedStartLine := node.StartPoint.Row + 1
	expectedEndLine := node.EndPoint.Row + 1

	if pos.StartLine != expectedStartLine {
		t.Errorf("StartLine: got %d, want %d (Row %d + 1)", pos.StartLine, expectedStartLine, node.StartPoint.Row)
	}
	if pos.EndLine != expectedEndLine {
		t.Errorf("EndLine: got %d, want %d (Row %d + 1)", pos.EndLine, expectedEndLine, node.EndPoint.Row)
	}
}

func TestPositionFromNode_ColumnMapping(t *testing.T) {
	// Test that columns map unchanged (both 0-based byte offsets within a line).
	source := "package main"
	parser := bage.NewParser()
	tree, err := parser.Parse(context.Background(), bage.LangGo, []byte(source))
	if err != nil {
		t.Fatalf("failed to parse: %v", err)
	}
	defer tree.Close()

	if tree.Root == nil {
		t.Fatal("tree.Root is nil")
	}

	node := tree.Root
	pos := positionFromNode(*node)

	if pos.StartCol != node.StartPoint.Col {
		t.Errorf("StartCol: got %d, want %d (unchanged)", pos.StartCol, node.StartPoint.Col)
	}
	if pos.EndCol != node.EndPoint.Col {
		t.Errorf("EndCol: got %d, want %d (unchanged)", pos.EndCol, node.EndPoint.Col)
	}
}

func TestPositionFromNode_ExactMapping(t *testing.T) {
	// Test exact byte and coordinate mapping via direct struct checks.
	// We construct a minimal valid Go source and verify the root node's position.
	source := "package main"
	parser := bage.NewParser()
	tree, err := parser.Parse(context.Background(), bage.LangGo, []byte(source))
	if err != nil {
		t.Fatalf("failed to parse: %v", err)
	}
	defer tree.Close()

	if tree.Root == nil {
		t.Fatal("root is nil")
	}

	pos := positionFromNode(*tree.Root)

	// The root node should span the entire source.
	if pos.StartByte != 0 {
		t.Errorf("StartByte: got %d, want 0", pos.StartByte)
	}
	if pos.EndByte != len(source) {
		t.Errorf("EndByte: got %d, want %d", pos.EndByte, len(source))
	}
	// Both start and end at row 0, so lines are 1-based: row 0 → line 1.
	if pos.StartLine != 1 {
		t.Errorf("StartLine: got %d, want 1", pos.StartLine)
	}
	if pos.EndLine != 1 {
		t.Errorf("EndLine: got %d, want 1", pos.EndLine)
	}
	// Columns should be 0-based byte offsets within the row.
	if pos.StartCol != 0 {
		t.Errorf("StartCol: got %d, want 0", pos.StartCol)
	}
}
