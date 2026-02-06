// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import "testing"

// TestIsLikelyGitHash verifies hash detection.
func TestIsLikelyGitHash(t *testing.T) {
	if !isLikelyGitHash("3b93b3b1") {
		t.Fatalf("expected hash to be valid")
	}
	if isLikelyGitHash("not-a-hash") {
		t.Fatalf("expected hash to be invalid")
	}
}

// TestValidateCommitHash verifies validation errors.
func TestValidateCommitHash(t *testing.T) {
	if err := validateCommitHash(""); err == nil {
		t.Fatalf("expected error for empty commit")
	}
	if err := validateCommitHash("nope"); err == nil {
		t.Fatalf("expected error for invalid commit")
	}
	if err := validateCommitHash("abcdef1"); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
}
