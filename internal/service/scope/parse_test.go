// Tests for the ParseArtifactRef, ParseOptionalRepoRef, and ParseScopedRepoRef
// scope parsers.
//
// The behavior under test mirrors the private parseArtifactRef helper in
// internal/cli/mcp_queries.go and the private parseOptionalRepoRef +
// parseScopedRepoRef helpers in internal/cli/mcp_tools.go that this package
// extracts.
package scope

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestParseArtifactRef_Variants_ReturnsExpected exercises ParseArtifactRef
// across the documented input matrix: empty input, bare ArtifactID, the
// ArtifactID@branch form, leading/trailing whitespace handling, and the
// "@branch" empty-id error case. The expected behavior is byte-identical to
// the lowercase parseArtifactRef helper at internal/cli/mcp_queries.go:81-95.
func TestParseArtifactRef_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name      string
		value     string
		want      core.ArtifactRef
		wantErr   bool
		errSubstr string
	}{
		{
			name:      "empty string errors with empty-ref message",
			value:     "",
			wantErr:   true,
			errSubstr: "artifact_ref is empty",
		},
		{
			name:      "whitespace-only string errors with empty-ref message",
			value:     "   \t  ",
			wantErr:   true,
			errSubstr: "artifact_ref is empty",
		},
		{
			name:  "bare artifact id",
			value: "github.com/evanmschultz/hylla",
			want:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
		},
		{
			name:  "bare artifact id with surrounding whitespace",
			value: "  github.com/evanmschultz/hylla  ",
			want:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
		},
		{
			name:  "artifact id at branch",
			value: "github.com/evanmschultz/hylla@main",
			want:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
		},
		{
			name:  "artifact id at branch trims both halves",
			value: "  github.com/evanmschultz/hylla  @  main  ",
			want:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
		},
		{
			name:  "artifact id at empty branch yields empty branch",
			value: "github.com/evanmschultz/hylla@",
			want:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: ""},
		},
		{
			name:      "@branch with empty id errors",
			value:     "@main",
			wantErr:   true,
			errSubstr: "artifact_ref artifact_id is empty",
		},
		{
			name:      "leading whitespace before @ with empty id errors",
			value:     "   @main",
			wantErr:   true,
			errSubstr: "artifact_ref artifact_id is empty",
		},
		{
			name:  "two @ signs only split on the first",
			value: "github.com/evanmschultz/hylla@feature@beta",
			want:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "feature@beta"},
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got, err := ParseArtifactRef(tt.value)
			if tt.wantErr {
				if err == nil {
					t.Fatalf("ParseArtifactRef(%q) = %#v, nil; want error", tt.value, got)
				}
				if tt.errSubstr != "" && !strings.Contains(err.Error(), tt.errSubstr) {
					t.Fatalf("ParseArtifactRef(%q) error = %q; want substring %q", tt.value, err, tt.errSubstr)
				}
				if got != (core.ArtifactRef{}) {
					t.Fatalf("ParseArtifactRef(%q) error path returned non-zero ref %#v", tt.value, got)
				}
				return
			}
			if err != nil {
				t.Fatalf("ParseArtifactRef(%q) unexpected error: %v", tt.value, err)
			}
			if got != tt.want {
				t.Fatalf("ParseArtifactRef(%q) = %#v; want %#v", tt.value, got, tt.want)
			}
		})
	}
}

// TestParseOptionalRepoRef_Variants_ReturnsExpected exercises
// ParseOptionalRepoRef. Empty input returns the zero ArtifactRef without
// error; non-empty input delegates to ParseArtifactRef and inherits its
// behavior (including the "@branch" empty-id error). Behavior mirrors
// internal/cli/mcp_tools.go:1804-1811 parseOptionalRepoRef.
func TestParseOptionalRepoRef_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name      string
		value     string
		want      core.ArtifactRef
		wantErr   bool
		errSubstr string
	}{
		{
			name:  "empty string returns zero ref no error",
			value: "",
			want:  core.ArtifactRef{},
		},
		{
			name:  "whitespace-only string returns zero ref no error",
			value: "   \t  ",
			want:  core.ArtifactRef{},
		},
		{
			name:  "bare artifact id delegates to ParseArtifactRef",
			value: "github.com/evanmschultz/hylla",
			want:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
		},
		{
			name:  "artifact id at branch delegates to ParseArtifactRef",
			value: "github.com/evanmschultz/hylla@main",
			want:  core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
		},
		{
			name:      "@branch propagates ParseArtifactRef empty-id error",
			value:     "@main",
			wantErr:   true,
			errSubstr: "artifact_ref artifact_id is empty",
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got, err := ParseOptionalRepoRef(tt.value)
			if tt.wantErr {
				if err == nil {
					t.Fatalf("ParseOptionalRepoRef(%q) = %#v, nil; want error", tt.value, got)
				}
				if tt.errSubstr != "" && !strings.Contains(err.Error(), tt.errSubstr) {
					t.Fatalf("ParseOptionalRepoRef(%q) error = %q; want substring %q", tt.value, err, tt.errSubstr)
				}
				if got != (core.ArtifactRef{}) {
					t.Fatalf("ParseOptionalRepoRef(%q) error path returned non-zero ref %#v", tt.value, got)
				}
				return
			}
			if err != nil {
				t.Fatalf("ParseOptionalRepoRef(%q) unexpected error: %v", tt.value, err)
			}
			if got != tt.want {
				t.Fatalf("ParseOptionalRepoRef(%q) = %#v; want %#v", tt.value, got, tt.want)
			}
		})
	}
}

// TestParseScopedRepoRef_Variants_ReturnsExpected exercises ParseScopedRepoRef
// across its (repoRefValue, branchValue) combinatorics: empty repo + empty
// branch, empty repo + non-empty branch (error), bare repo + branch (override
// applied), repo@branchA + branchB (override replaces branchA), and the
// upstream ParseArtifactRef error propagation. Behavior mirrors
// internal/cli/mcp_tools.go:1762-1777 parseScopedRepoRef.
func TestParseScopedRepoRef_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name         string
		repoRefValue string
		branchValue  string
		want         core.ArtifactRef
		wantErr      bool
		errSubstr    string
	}{
		{
			name:         "empty repo and empty branch returns zero ref",
			repoRefValue: "",
			branchValue:  "",
			want:         core.ArtifactRef{},
		},
		{
			name:         "empty repo and whitespace-only branch returns zero ref",
			repoRefValue: "",
			branchValue:  "   \t  ",
			want:         core.ArtifactRef{},
		},
		{
			name:         "empty repo and non-empty branch errors",
			repoRefValue: "",
			branchValue:  "main",
			wantErr:      true,
			errSubstr:    "branch requires artifact_ref",
		},
		{
			name:         "whitespace repo and non-empty branch errors",
			repoRefValue: "   ",
			branchValue:  "main",
			wantErr:      true,
			errSubstr:    "branch requires artifact_ref",
		},
		{
			name:         "bare repo no branch returns repo with empty branch",
			repoRefValue: "github.com/evanmschultz/hylla",
			branchValue:  "",
			want:         core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla"},
		},
		{
			name:         "bare repo with branch override sets branch",
			repoRefValue: "github.com/evanmschultz/hylla",
			branchValue:  "main",
			want:         core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
		},
		{
			name:         "bare repo with whitespace-padded branch trims branch",
			repoRefValue: "github.com/evanmschultz/hylla",
			branchValue:  "  feature  ",
			want:         core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "feature"},
		},
		{
			name:         "repo with embedded branch and no override preserves embedded branch",
			repoRefValue: "github.com/evanmschultz/hylla@feature",
			branchValue:  "",
			want:         core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "feature"},
		},
		{
			name:         "repo with embedded branch plus override replaces embedded branch",
			repoRefValue: "github.com/evanmschultz/hylla@feature",
			branchValue:  "main",
			want:         core.ArtifactRef{ArtifactID: "github.com/evanmschultz/hylla", Branch: "main"},
		},
		{
			name:         "upstream parse error propagates",
			repoRefValue: "@main",
			branchValue:  "",
			wantErr:      true,
			errSubstr:    "artifact_ref artifact_id is empty",
		},
		{
			name:         "upstream parse error propagates even with branch override present",
			repoRefValue: "@main",
			branchValue:  "release",
			wantErr:      true,
			errSubstr:    "artifact_ref artifact_id is empty",
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()

			got, err := ParseScopedRepoRef(tt.repoRefValue, tt.branchValue)
			if tt.wantErr {
				if err == nil {
					t.Fatalf("ParseScopedRepoRef(%q, %q) = %#v, nil; want error", tt.repoRefValue, tt.branchValue, got)
				}
				if tt.errSubstr != "" && !strings.Contains(err.Error(), tt.errSubstr) {
					t.Fatalf("ParseScopedRepoRef(%q, %q) error = %q; want substring %q", tt.repoRefValue, tt.branchValue, err, tt.errSubstr)
				}
				if got != (core.ArtifactRef{}) {
					t.Fatalf("ParseScopedRepoRef(%q, %q) error path returned non-zero ref %#v", tt.repoRefValue, tt.branchValue, got)
				}
				return
			}
			if err != nil {
				t.Fatalf("ParseScopedRepoRef(%q, %q) unexpected error: %v", tt.repoRefValue, tt.branchValue, err)
			}
			if got != tt.want {
				t.Fatalf("ParseScopedRepoRef(%q, %q) = %#v; want %#v", tt.repoRefValue, tt.branchValue, got, tt.want)
			}
		})
	}
}
