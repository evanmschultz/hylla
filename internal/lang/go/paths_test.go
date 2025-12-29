package golang

import "testing"

// TestPathFromURI verifies file URI conversion to paths.
func TestPathFromURI(t *testing.T) {
	path, err := PathFromURI("file:///tmp/main.go")
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if path != "/tmp/main.go" {
		t.Fatalf("expected /tmp/main.go, got %q", path)
	}
}
