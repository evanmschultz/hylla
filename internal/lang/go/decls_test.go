package golang

import "testing"

// TestRangeContains verifies range containment rules for positions.
func TestRangeContains(t *testing.T) {
	rng := Range{
		Start: Position{Line: 2, Column: 3},
		End:   Position{Line: 4, Column: 1},
	}

	tests := []struct {
		name string
		pos  Position
		want bool
	}{
		{name: "before", pos: Position{Line: 2, Column: 2}, want: false},
		{name: "start", pos: Position{Line: 2, Column: 3}, want: true},
		{name: "middle", pos: Position{Line: 3, Column: 0}, want: true},
		{name: "end", pos: Position{Line: 4, Column: 1}, want: true},
		{name: "after", pos: Position{Line: 4, Column: 2}, want: false},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			if got := RangeContains(rng, test.pos); got != test.want {
				t.Fatalf("expected %v, got %v", test.want, got)
			}
		})
	}
}

// TestFindDeclAt verifies declaration lookup by URI and position.
func TestFindDeclAt(t *testing.T) {
	files := []File{
		{
			URI: "file:///tmp/main.go",
			Decls: []Decl{
				{
					Name:      "Run",
					SpanRange: Range{Start: Position{Line: 1, Column: 0}, End: Position{Line: 1, Column: 3}},
				},
				{
					Name:      "Do",
					SpanRange: Range{Start: Position{Line: 3, Column: 1}, End: Position{Line: 3, Column: 2}},
				},
			},
		},
	}

	decl, ok := FindDeclAt(files, "file:///tmp/main.go", Position{Line: 3, Column: 1})
	if !ok {
		t.Fatalf("expected declaration")
	}
	if decl.Name != "Do" {
		t.Fatalf("expected Do, got %q", decl.Name)
	}
}
