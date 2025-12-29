package golang

import (
	"path/filepath"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestIsTestFile verifies test file detection.
func TestIsTestFile(t *testing.T) {
	tests := []struct {
		name string
		path string
		want bool
	}{
		{name: "test file", path: "foo_test.go", want: true},
		{name: "non test file", path: "foo.go", want: false},
		{name: "empty", path: "", want: false},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			if got := IsTestFile(test.path); got != test.want {
				t.Fatalf("expected %v, got %v", test.want, got)
			}
		})
	}
}

// TestIsTestPackage verifies test package detection.
func TestIsTestPackage(t *testing.T) {
	tests := []struct {
		name string
		pkg  string
		want bool
	}{
		{name: "test package", pkg: "foo_test", want: true},
		{name: "non test package", pkg: "foo", want: false},
		{name: "empty", pkg: "", want: false},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			if got := IsTestPackage(test.pkg); got != test.want {
				t.Fatalf("expected %v, got %v", test.want, got)
			}
		})
	}
}

// TestIsTestEntrypoint verifies Go test function name detection.
func TestIsTestEntrypoint(t *testing.T) {
	tests := []struct {
		name string
		fn   string
		want bool
	}{
		{name: "test", fn: "TestThing", want: true},
		{name: "benchmark", fn: "BenchmarkThing", want: true},
		{name: "fuzz", fn: "FuzzThing", want: true},
		{name: "example", fn: "ExampleThing", want: true},
		{name: "lowercase suffix", fn: "Testthing", want: false},
		{name: "bare prefix", fn: "Test", want: false},
		{name: "no prefix", fn: "RunTest", want: false},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			if got := IsTestEntrypoint(test.fn); got != test.want {
				t.Fatalf("expected %v, got %v", test.want, got)
			}
		})
	}
}

// TestVisibilityForName verifies exported identifier detection.
func TestVisibilityForName(t *testing.T) {
	tests := []struct {
		name string
		id   string
		want core.Visibility
	}{
		{name: "exported", id: "Run", want: core.VisibilityPublic},
		{name: "unexported", id: "run", want: core.VisibilityPrivate},
		{name: "empty", id: "", want: core.VisibilityPrivate},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			if got := VisibilityForName(test.id); got != test.want {
				t.Fatalf("expected %q, got %q", test.want, got)
			}
		})
	}
}

// TestIsInternalImport verifies internal import path detection.
func TestIsInternalImport(t *testing.T) {
	tests := []struct {
		name string
		path string
		want bool
	}{
		{name: "internal path", path: filepath.ToSlash("example.com/foo/internal/bar"), want: true},
		{name: "internal prefix", path: filepath.ToSlash("internal/foo"), want: true},
		{name: "internal suffix", path: filepath.ToSlash("example.com/foo/internal"), want: true},
		{name: "non internal path", path: "example.com/foo/bar", want: false},
		{name: "empty", path: "", want: false},
	}

	for _, test := range tests {
		test := test
		t.Run(test.name, func(t *testing.T) {
			if got := IsInternalImport(test.path); got != test.want {
				t.Fatalf("expected %v, got %v", test.want, got)
			}
		})
	}
}
