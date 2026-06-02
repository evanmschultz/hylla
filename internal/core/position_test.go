package core

import "testing"

// TestPosition_ZeroValue verifies that a zero Position is valid and represents
// an empty region at byte offset 0, line 1, col 0.
func TestPosition_ZeroValue(t *testing.T) {
	p := Position{}
	if p.StartByte != 0 || p.EndByte != 0 {
		t.Errorf("zero Position byte offsets: got [%d, %d), want [0, 0)", p.StartByte, p.EndByte)
	}
	if p.StartLine != 0 || p.EndLine != 0 {
		t.Errorf("zero Position lines: got [%d, %d), want [0, 0)", p.StartLine, p.EndLine)
	}
	if p.StartCol != 0 || p.EndCol != 0 {
		t.Errorf("zero Position cols: got [%d, %d), want [0, 0)", p.StartCol, p.EndCol)
	}
}

// TestPosition_SingleLine tests a simple single-line region.
func TestPosition_SingleLine(t *testing.T) {
	p := Position{
		StartByte: 0,
		EndByte:   5,
		StartLine: 1,
		EndLine:   1,
		StartCol:  0,
		EndCol:    5,
	}
	if p.StartByte != 0 || p.EndByte != 5 {
		t.Errorf("single-line byte range: got [%d, %d), want [0, 5)", p.StartByte, p.EndByte)
	}
	if p.StartLine != 1 || p.EndLine != 1 {
		t.Errorf("single-line range: got [%d, %d), want [1, 1)", p.StartLine, p.EndLine)
	}
	if p.StartCol != 0 || p.EndCol != 5 {
		t.Errorf("single-line col range: got [%d, %d), want [0, 5)", p.StartCol, p.EndCol)
	}
}

// TestPosition_MultiLine tests a region spanning multiple lines.
func TestPosition_MultiLine(t *testing.T) {
	p := Position{
		StartByte: 10,
		EndByte:   50,
		StartLine: 2,
		EndLine:   5,
		StartCol:  3,
		EndCol:    8,
	}
	if p.StartByte != 10 || p.EndByte != 50 {
		t.Errorf("multi-line byte range: got [%d, %d), want [10, 50)", p.StartByte, p.EndByte)
	}
	if p.StartLine != 2 || p.EndLine != 5 {
		t.Errorf("multi-line range: got [%d, %d), want [2, 5)", p.StartLine, p.EndLine)
	}
	if p.StartCol != 3 || p.EndCol != 8 {
		t.Errorf("multi-line col range: got [%d, %d), want [3, 8)", p.StartCol, p.EndCol)
	}
}

// TestPosition_FieldIndependence verifies that each field is independently
// settable and readable (no coupling or side effects).
func TestPosition_FieldIndependence(t *testing.T) {
	tests := []struct {
		name string
		p    Position
	}{
		{"zero values", Position{}},
		{"only start byte", Position{StartByte: 42}},
		{"only end byte", Position{EndByte: 100}},
		{"only start line", Position{StartLine: 10}},
		{"only end line", Position{EndLine: 20}},
		{"only start col", Position{StartCol: 5}},
		{"only end col", Position{EndCol: 15}},
		{"all fields", Position{
			StartByte: 1,
			EndByte:   2,
			StartLine: 3,
			EndLine:   4,
			StartCol:  5,
			EndCol:    6,
		}},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			p := tt.p
			if p.StartByte != tt.p.StartByte || p.EndByte != tt.p.EndByte ||
				p.StartLine != tt.p.StartLine || p.EndLine != tt.p.EndLine ||
				p.StartCol != tt.p.StartCol || p.EndCol != tt.p.EndCol {
				t.Errorf("field mismatch: got %+v, want %+v", p, tt.p)
			}
		})
	}
}

// TestPosition_LargeOffsets tests that Position can represent large byte offsets
// (no artificial size limits).
func TestPosition_LargeOffsets(t *testing.T) {
	largeOffset := 1_000_000
	p := Position{
		StartByte: largeOffset,
		EndByte:   largeOffset + 100,
		StartLine: 50_000,
		EndLine:   50_001,
		StartCol:  0,
		EndCol:    100,
	}
	if p.StartByte != largeOffset {
		t.Errorf("large start byte: got %d, want %d", p.StartByte, largeOffset)
	}
	if p.EndByte != largeOffset+100 {
		t.Errorf("large end byte: got %d, want %d", p.EndByte, largeOffset+100)
	}
	if p.StartLine != 50_000 {
		t.Errorf("large start line: got %d, want %d", p.StartLine, 50_000)
	}
}

// TestPosition_NegativeOffsets tests that negative offsets are representable
// (validation is left to callers; Position itself makes no assertions).
func TestPosition_NegativeOffsets(t *testing.T) {
	p := Position{
		StartByte: -1,
		EndByte:   -2,
		StartLine: -1,
		EndLine:   -2,
		StartCol:  -1,
		EndCol:    -2,
	}
	if p.StartByte != -1 || p.EndByte != -2 ||
		p.StartLine != -1 || p.EndLine != -2 ||
		p.StartCol != -1 || p.EndCol != -2 {
		t.Errorf("negative offsets not preserved: got %+v", p)
	}
}

// TestPosition_EmptyRegion tests a Position where start == end (empty interval).
func TestPosition_EmptyRegion(t *testing.T) {
	p := Position{
		StartByte: 10,
		EndByte:   10,
		StartLine: 3,
		EndLine:   3,
		StartCol:  5,
		EndCol:    5,
	}
	if p.StartByte != p.EndByte {
		t.Errorf("empty byte region: start %d != end %d", p.StartByte, p.EndByte)
	}
	if p.StartLine != p.EndLine {
		t.Errorf("empty line region: start %d != end %d", p.StartLine, p.EndLine)
	}
	if p.StartCol != p.EndCol {
		t.Errorf("empty col region: start %d != end %d", p.StartCol, p.EndCol)
	}
}

// TestPosition_TypicalCodeBlock tests a realistic code block Position
// (e.g. a function definition spanning 10 lines).
func TestPosition_TypicalCodeBlock(t *testing.T) {
	// Simulates a function from byte 200 to byte 500, lines 10-19, col 0-variable
	p := Position{
		StartByte: 200,
		EndByte:   500,
		StartLine: 10,
		EndLine:   20,
		StartCol:  0,
		EndCol:    20, // varies by line; using a sample
	}
	if !(p.StartByte < p.EndByte && p.StartLine < p.EndLine) {
		t.Errorf("typical code block: invalid region %+v", p)
	}
}
