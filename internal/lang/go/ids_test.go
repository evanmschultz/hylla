package golang

import "testing"

// TestBuildSymbol verifies receiver-qualified symbol formatting.
func TestBuildSymbol(t *testing.T) {
	tests := []struct {
		name string
		def  Definition
		want string
	}{
		{
			name: "function",
			def:  Definition{Name: "Run"},
			want: "Run",
		},
		{
			name: "method",
			def:  Definition{Name: "Do", Receiver: "Thing"},
			want: "Thing.Do",
		},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			if got := BuildSymbol(test.def); got != test.want {
				t.Fatalf("expected %q, got %q", test.want, got)
			}
		})
	}
}

// TestBuildID verifies the import path and symbol join semantics.
func TestBuildID(t *testing.T) {
	tests := []struct {
		name       string
		importPath string
		def        Definition
		want       string
	}{
		{
			name:       "package only",
			importPath: "example.com/mod/pkg",
			def:        Definition{},
			want:       "example.com/mod/pkg",
		},
		{
			name:       "function",
			importPath: "example.com/mod/pkg",
			def:        Definition{Name: "Run"},
			want:       "example.com/mod/pkg/Run",
		},
		{
			name:       "method",
			importPath: "example.com/mod/pkg",
			def:        Definition{Name: "Do", Receiver: "Thing"},
			want:       "example.com/mod/pkg/Thing.Do",
		},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			if got := BuildID(test.importPath, test.def); got != test.want {
				t.Fatalf("expected %q, got %q", test.want, got)
			}
		})
	}
}
