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

// TestIsLikelySemverVersionTag verifies semver tag detection.
func TestIsLikelySemverVersionTag(t *testing.T) {
	if !isLikelySemverVersionTag("v1.2.3") {
		t.Fatalf("expected version tag to be valid")
	}
	if !isLikelySemverVersionTag("v1.2.3-rc.1") {
		t.Fatalf("expected prerelease tag to be valid")
	}
	if !isLikelySemverVersionTag("sub/v1.2.3") {
		t.Fatalf("expected module-prefixed version tag to be valid")
	}
	if isLikelySemverVersionTag("1.2.3") {
		t.Fatalf("expected version tag without prefix to be invalid")
	}
	if isLikelySemverVersionTag("sub/1.2.3") {
		t.Fatalf("expected module prefix without semver v-tag to be invalid")
	}
	if isLikelySemverVersionTag("sub//v1.2.3") {
		t.Fatalf("expected malformed module prefix to be invalid")
	}
}

// TestValidateSemverVersionTag verifies version tag validation errors.
func TestValidateSemverVersionTag(t *testing.T) {
	if err := validateSemverVersionTag(""); err == nil {
		t.Fatalf("expected error for empty version")
	}
	if err := validateSemverVersionTag("0.4.0"); err == nil {
		t.Fatalf("expected missing-v version to be invalid")
	}
	if err := validateSemverVersionTag("sub/0.4.0"); err == nil {
		t.Fatalf("expected missing-v module-prefixed version to be invalid")
	}
	if err := validateSemverVersionTag("sub//v0.4.0"); err == nil {
		t.Fatalf("expected malformed module-prefixed version to be invalid")
	}
	if err := validateSemverVersionTag("v0.4.0"); err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if err := validateSemverVersionTag("sub/v0.4.0"); err != nil {
		t.Fatalf("unexpected module-prefixed error: %v", err)
	}
}

// TestNormalizeGitHubRepoInput verifies GitHub shorthand and URL forms normalize to clone URLs.
func TestNormalizeGitHubRepoInput(t *testing.T) {
	tests := []struct {
		name  string
		input string
		want  string
	}{
		{
			name:  "owner/repo",
			input: "acme/project",
			want:  "https://github.com/acme/project.git",
		},
		{
			name:  "owner/repo.git",
			input: "acme/project.git",
			want:  "https://github.com/acme/project.git",
		},
		{
			name:  "github.com path",
			input: "github.com/acme/project",
			want:  "https://github.com/acme/project.git",
		},
		{
			name:  "https url",
			input: "https://github.com/acme/project.git",
			want:  "https://github.com/acme/project.git",
		},
		{
			name:  "ssh url",
			input: "git@github.com:acme/project.git",
			want:  "https://github.com/acme/project.git",
		},
	}
	for _, testCase := range tests {
		testCase := testCase
		t.Run(testCase.name, func(t *testing.T) {
			got, err := normalizeGitHubRepoInput(testCase.input)
			if err != nil {
				t.Fatalf("normalizeGitHubRepoInput(%q): %v", testCase.input, err)
			}
			if got != testCase.want {
				t.Fatalf("normalizeGitHubRepoInput(%q) = %q, want %q", testCase.input, got, testCase.want)
			}
		})
	}
}

// TestNormalizeGitHubRepoInput_Errors verifies invalid repo inputs fail fast.
func TestNormalizeGitHubRepoInput_Errors(t *testing.T) {
	tests := []string{
		"",
		"gitlab.com/acme/project",
		"https://gitlab.com/acme/project",
		"acme/project/extra",
		"acme",
	}
	for _, input := range tests {
		input := input
		t.Run(input, func(t *testing.T) {
			if _, err := normalizeGitHubRepoInput(input); err == nil {
				t.Fatalf("expected normalizeGitHubRepoInput(%q) to fail", input)
			}
		})
	}
}
