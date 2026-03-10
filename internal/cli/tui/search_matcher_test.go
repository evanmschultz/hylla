// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"reflect"
	"testing"

	"github.com/charmbracelet/huh"
)

// TestFZFLikeQueryMatch_Operators verifies fzf-like operator handling across token modes.
func TestFZFLikeQueryMatch_Operators(t *testing.T) {
	tests := []struct {
		name      string
		candidate string
		query     string
		want      bool
	}{
		{
			name:      "fuzzy subsequence default token mode",
			candidate: "charmbracelet/fang",
			query:     "cb/fn",
			want:      true,
		},
		{
			name:      "leading apostrophe exact positive",
			candidate: "acme/release-v1",
			query:     "'release-v1",
			want:      true,
		},
		{
			name:      "standalone apostrophe exact positive",
			candidate: "acme/release-v1",
			query:     "' release-v1",
			want:      true,
		},
		{
			name:      "leading apostrophe exact negative",
			candidate: "acme/release-v1",
			query:     "'rlv1",
			want:      false,
		},
		{
			name:      "prefix anchor positive",
			candidate: "main",
			query:     "^ma",
			want:      true,
		},
		{
			name:      "standalone prefix anchor positive",
			candidate: "main",
			query:     "^ ma",
			want:      true,
		},
		{
			name:      "prefix anchor negative",
			candidate: "domain",
			query:     "^main",
			want:      false,
		},
		{
			name:      "suffix anchor positive",
			candidate: "acme/tool",
			query:     "tool$",
			want:      true,
		},
		{
			name:      "leading dollar suffix anchor positive",
			candidate: "acme/tool",
			query:     "$tool",
			want:      true,
		},
		{
			name:      "standalone leading dollar suffix anchor positive",
			candidate: "acme/tool",
			query:     "$ tool",
			want:      true,
		},
		{
			name:      "suffix anchor negative",
			candidate: "acme/tooling",
			query:     "tool$",
			want:      false,
		},
		{
			name:      "combined prefix and suffix exact positive",
			candidate: "main",
			query:     "^main$",
			want:      true,
		},
		{
			name:      "combined prefix and suffix exact negative",
			candidate: "main branch",
			query:     "^main$",
			want:      false,
		},
		{
			name:      "multiple tokens must all match",
			candidate: "acme/tool",
			query:     "^acme tool$",
			want:      true,
		},
		{
			name:      "multiple tokens fail when one misses",
			candidate: "acme/tooling",
			query:     "^acme tool$",
			want:      false,
		},
	}
	for _, testCase := range tests {
		if got := fzfLikeQueryMatch(testCase.candidate, testCase.query); got != testCase.want {
			t.Fatalf("%s: fzfLikeQueryMatch(%q, %q) = %v, want %v", testCase.name, testCase.candidate, testCase.query, got, testCase.want)
		}
	}
}

// TestFilterSelectOptionsWithFZFQuery_PreservesActionRows verifies non-search action options remain visible.
func TestFilterSelectOptionsWithFZFQuery_PreservesActionRows(t *testing.T) {
	options := []huh.Option[string]{
		huh.NewOption("main (default)", "main"),
		huh.NewOption("release/v1", "release/v1"),
		huh.NewOption("Enter branch manually", "__manual_branch__"),
	}
	filtered := filterSelectOptionsWithFZFQuery(
		options,
		"zzzz$",
		"",
		stringSet("__manual_branch__"),
	)
	want := []string{"__manual_branch__"}
	got := make([]string, 0, len(filtered))
	for _, option := range filtered {
		got = append(got, option.Value)
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("filtered values = %#v, want %#v", got, want)
	}
}

// TestFilterSelectOptionsWithFZFQuery_PreservesSelectedValue verifies active selections stay visible while filtering.
func TestFilterSelectOptionsWithFZFQuery_PreservesSelectedValue(t *testing.T) {
	options := []huh.Option[string]{
		huh.NewOption("3b93b3b1 latest", "commit:3b93b3b1"),
		huh.NewOption("72ab9d10 previous", "commit:72ab9d10"),
		huh.NewOption("Enter commit hash manually", "__manual_commit__"),
	}
	filtered := filterSelectOptionsWithFZFQuery(
		options,
		"nomatch",
		"commit:72ab9d10",
		stringSet("__manual_commit__"),
	)
	want := []string{"commit:72ab9d10", "__manual_commit__"}
	got := make([]string, 0, len(filtered))
	for _, option := range filtered {
		got = append(got, option.Value)
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("filtered values = %#v, want %#v", got, want)
	}
}

// TestFilterSelectOptionsWithFZFQuery_EmptyQueryReturnsAll verifies empty queries preserve full option order.
func TestFilterSelectOptionsWithFZFQuery_EmptyQueryReturnsAll(t *testing.T) {
	options := []huh.Option[string]{
		huh.NewOption("Type manually", ""),
		huh.NewOption("acme/project", "acme/project"),
		huh.NewOption("zed/tooling", "zed/tooling"),
	}
	filtered := filterSelectOptionsWithFZFQuery(options, "", "", stringSet(""))
	if !reflect.DeepEqual(filtered, options) {
		t.Fatalf("filtered options changed for empty query")
	}
}

// TestFZFLikeQueryTokens verifies standalone operator tokens are merged with following terms.
func TestFZFLikeQueryTokens(t *testing.T) {
	tests := []struct {
		name  string
		query string
		want  []string
	}{
		{
			name:  "merges standalone operators",
			query: "' term ^ prefix $ suffix",
			want:  []string{"'term", "^prefix", "$suffix"},
		},
		{
			name:  "preserves inline operators",
			query: "^main tooling$",
			want:  []string{"^main", "tooling$"},
		},
		{
			name:  "trailing standalone operator stays tokenized",
			query: "$",
			want:  []string{"$"},
		},
	}
	for _, testCase := range tests {
		got := fzfLikeQueryTokens(testCase.query)
		if !reflect.DeepEqual(got, testCase.want) {
			t.Fatalf("%s: fzfLikeQueryTokens(%q) = %#v, want %#v", testCase.name, testCase.query, got, testCase.want)
		}
	}
}
