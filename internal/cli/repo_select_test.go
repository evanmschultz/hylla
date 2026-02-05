// Package cli provides tests for repo selection helpers.
package cli

import "testing"

// TestSupportsVersionSelection verifies version selection detection.
func TestSupportsVersionSelection(t *testing.T) {
	if supportsVersionSelection("", "") {
		t.Fatalf("expected no version support")
	}
	if !supportsVersionSelection("v1.2.3", "") {
		t.Fatalf("expected release to enable version support")
	}
	if !supportsVersionSelection("", "v0.4.4") {
		t.Fatalf("expected tag to enable version support")
	}
}

// TestIsLikelyGitHash verifies commit hash detection.
func TestIsLikelyGitHash(t *testing.T) {
	cases := []struct {
		value string
		want  bool
	}{
		{value: "abc1234", want: true},
		{value: "ABCDEF1", want: true},
		{value: "1234567890abcdef1234567890abcdef12345678", want: true},
		{value: "1234", want: false},
		{value: "zzzzzzz", want: false},
		{value: "1234567g", want: false},
		{value: "1234567890abcdef1234567890abcdef123456789", want: false},
	}
	for _, tc := range cases {
		if got := isLikelyGitHash(tc.value); got != tc.want {
			t.Fatalf("isLikelyGitHash(%q) = %v, want %v", tc.value, got, tc.want)
		}
	}
}

// TestValidateCommitHash verifies commit hash validation errors.
func TestValidateCommitHash(t *testing.T) {
	if err := validateCommitHash(""); err == nil {
		t.Fatalf("expected empty hash error")
	}
	if err := validateCommitHash("zzzzzzz"); err == nil {
		t.Fatalf("expected invalid hash error")
	}
	if err := validateCommitHash("abc1234"); err != nil {
		t.Fatalf("expected valid hash, got %v", err)
	}
}
