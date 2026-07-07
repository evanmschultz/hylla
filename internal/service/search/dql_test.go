package search

import (
	"strings"
	"testing"

	"github.com/evanmschultz/hylla/internal/core"
)

// TestNormalizeSearchVisibilityMode_Variants_ReturnsExpected verifies that
// NormalizeSearchVisibilityMode maps inputs to the expected canonical mode string.
func TestNormalizeSearchVisibilityMode_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		input string
		want  string
	}{
		{"public_only_default", "", "public_only"},
		{"public_only_explicit", "public_only", "public_only"},
		{"include_private", "include_private", "include_private"},
		{"unknown_defaults_to_public_only", "unknown", "public_only"},
		{"whitespace_trimmed_include_private", "  include_private  ", "include_private"},
		{"whitespace_trimmed_unknown", "  foo  ", "public_only"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := NormalizeSearchVisibilityMode(tc.input)
			if got != tc.want {
				t.Errorf("NormalizeSearchVisibilityMode(%q) = %q, want %q", tc.input, got, tc.want)
			}
		})
	}
}

// TestNormalizeSearchTestMode_Variants_ReturnsExpected verifies that
// NormalizeSearchTestMode maps inputs to the expected canonical mode string.
func TestNormalizeSearchTestMode_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		input string
		want  string
	}{
		{"hide_tests_default", "", "hide_tests"},
		{"hide_tests_explicit", "hide_tests", "hide_tests"},
		{"include_tests", "include_tests", "include_tests"},
		{"unknown_defaults_to_hide_tests", "unknown", "hide_tests"},
		{"whitespace_trimmed_include_tests", "  include_tests  ", "include_tests"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := NormalizeSearchTestMode(tc.input)
			if got != tc.want {
				t.Errorf("NormalizeSearchTestMode(%q) = %q, want %q", tc.input, got, tc.want)
			}
		})
	}
}

// TestNormalizeSearchInternalMode_Variants_ReturnsExpected verifies that
// NormalizeSearchInternalMode maps inputs to the expected canonical mode string.
func TestNormalizeSearchInternalMode_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		input string
		want  string
	}{
		{"include_internal_default", "", "include_internal"},
		{"include_internal_explicit", "include_internal", "include_internal"},
		{"only_internal", "only_internal", "only_internal"},
		{"exclude_internal", "exclude_internal", "exclude_internal"},
		{"unknown_defaults_to_include_internal", "unknown", "include_internal"},
		{"whitespace_trimmed_only_internal", "  only_internal  ", "only_internal"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := NormalizeSearchInternalMode(tc.input)
			if got != tc.want {
				t.Errorf("NormalizeSearchInternalMode(%q) = %q, want %q", tc.input, got, tc.want)
			}
		})
	}
}

// TestNormalizeSearchIDMode_Variants_ReturnsExpected verifies that
// NormalizeSearchIDMode maps inputs to the expected canonical mode string.
func TestNormalizeSearchIDMode_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name  string
		input string
		want  string
	}{
		{"tail_symbol_default", "", "tail_symbol"},
		{"tail_symbol_explicit", "tail_symbol", "tail_symbol"},
		{"exact_full_id", "exact_full_id", "exact_full_id"},
		{"unknown_defaults_to_tail_symbol", "unknown", "tail_symbol"},
		{"whitespace_trimmed_exact_full_id", "  exact_full_id  ", "exact_full_id"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := NormalizeSearchIDMode(tc.input)
			if got != tc.want {
				t.Errorf("NormalizeSearchIDMode(%q) = %q, want %q", tc.input, got, tc.want)
			}
		})
	}
}

// TestEffectiveSearchVisibilityMode_Variants_ReturnsExpected verifies that
// EffectiveSearchVisibilityMode applies cross-mode visibility rules.
func TestEffectiveSearchVisibilityMode_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name           string
		visibilityMode string
		testMode       string
		want           string
	}{
		{"public_only_no_tests", "public_only", "hide_tests", "public_only"},
		{"include_tests_forces_include_private", "public_only", "include_tests", "include_private"},
		{"include_private_no_tests", "include_private", "hide_tests", "include_private"},
		{"include_private_include_tests", "include_private", "include_tests", "include_private"},
		{"unknown_visibility_no_tests", "unknown", "hide_tests", "public_only"},
		{"unknown_visibility_include_tests", "unknown", "include_tests", "include_private"},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := EffectiveSearchVisibilityMode(tc.visibilityMode, tc.testMode)
			if got != tc.want {
				t.Errorf("EffectiveSearchVisibilityMode(%q, %q) = %q, want %q",
					tc.visibilityMode, tc.testMode, got, tc.want)
			}
		})
	}
}

// TestSearchModeFilter_Variants_ReturnsExpected verifies that SearchModeFilter
// builds the expected filter clause.
func TestSearchModeFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name           string
		nodeType       string
		visibilityMode string
		testMode       string
		internalMode   string
		wantContains   []string
		wantAbsent     []string
	}{
		{
			name:           "project_no_filters",
			nodeType:       "project",
			visibilityMode: "public_only",
			testMode:       "hide_tests",
			internalMode:   "include_internal",
			wantAbsent:     []string{"visibility", "is_test", "internal"},
		},
		{
			name:           "block_public_hide_tests_include_internal",
			nodeType:       "code.Block",
			visibilityMode: "public_only",
			testMode:       "hide_tests",
			internalMode:   "include_internal",
			wantContains:   []string{`eq(visibility, "public")`, `NOT eq(is_test, true)`},
			wantAbsent:     []string{"internal"},
		},
		{
			name:           "block_include_private_include_tests",
			nodeType:       "code.Block",
			visibilityMode: "include_private",
			testMode:       "include_tests",
			internalMode:   "include_internal",
			wantAbsent:     []string{"visibility", "is_test", "internal"},
		},
		{
			name:           "block_exclude_internal",
			nodeType:       "code.Block",
			visibilityMode: "public_only",
			testMode:       "hide_tests",
			internalMode:   "exclude_internal",
			wantContains:   []string{`eq(visibility, "public")`, `NOT eq(is_test, true)`, `NOT eq(internal, true)`},
		},
		{
			name:           "block_only_internal",
			nodeType:       "code.Block",
			visibilityMode: "public_only",
			testMode:       "hide_tests",
			internalMode:   "only_internal",
			wantContains:   []string{`eq(visibility, "public")`, `NOT eq(is_test, true)`, `eq(internal, true)`},
		},
		{
			name:           "whitespace_node_type_project",
			nodeType:       "  project  ",
			visibilityMode: "public_only",
			testMode:       "hide_tests",
			internalMode:   "include_internal",
			wantAbsent:     []string{"visibility", "is_test", "internal"},
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := SearchModeFilter(tc.nodeType, tc.visibilityMode, tc.testMode, tc.internalMode)
			for _, want := range tc.wantContains {
				if !strings.Contains(got, want) {
					t.Errorf("SearchModeFilter(%q, %q, %q, %q) = %q, expected to contain %q",
						tc.nodeType, tc.visibilityMode, tc.testMode, tc.internalMode, got, want)
				}
			}
			for _, absent := range tc.wantAbsent {
				if strings.Contains(got, absent) {
					t.Errorf("SearchModeFilter(%q, %q, %q, %q) = %q, expected NOT to contain %q",
						tc.nodeType, tc.visibilityMode, tc.testMode, tc.internalMode, got, absent)
				}
			}
		})
	}
}

// TestBuildIDSearchFilter_Variants_ReturnsExpected verifies that BuildIDSearchFilter
// returns the correct DQL clause for each mode.
func TestBuildIDSearchFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name    string
		mode    string
		query   string
		want    string
		wantErr bool
	}{
		{
			name:  "tail_symbol_default",
			mode:  "tail_symbol",
			query: "MyFunc",
			want:  `anyofterms(tail_symbol, "MyFunc")`,
		},
		{
			name:  "exact_full_id",
			mode:  "exact_full_id",
			query: "internal/foo/bar.go::MyFunc",
			want:  `eq(id, "internal/foo/bar.go::MyFunc")`,
		},
		{
			name:  "unknown_mode_defaults_to_tail_symbol",
			mode:  "unknown",
			query: "MyFunc",
			want:  `anyofterms(tail_symbol, "MyFunc")`,
		},
		{
			name:    "empty_query_returns_error",
			mode:    "tail_symbol",
			query:   "",
			wantErr: true,
		},
		{
			name:    "whitespace_only_query_returns_error",
			mode:    "tail_symbol",
			query:   "   ",
			wantErr: true,
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, err := BuildIDSearchFilter(tc.mode, tc.query)
			if tc.wantErr {
				if err == nil {
					t.Errorf("BuildIDSearchFilter(%q, %q) expected error, got nil", tc.mode, tc.query)
				}
				return
			}
			if err != nil {
				t.Fatalf("BuildIDSearchFilter(%q, %q) unexpected error: %v", tc.mode, tc.query, err)
			}
			if got != tc.want {
				t.Errorf("BuildIDSearchFilter(%q, %q) = %q, want %q", tc.mode, tc.query, got, tc.want)
			}
		})
	}
}

// TestBuildKeywordFilter_Variants_ReturnsExpected verifies that BuildKeywordFilter
// constructs the expected OR filter clause.
func TestBuildKeywordFilter_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name         string
		fields       []string
		query        string
		idSearchMode string
		wantContains []string
		wantErr      bool
	}{
		{
			name:         "single_field_tail_symbol",
			fields:       []string{"summary"},
			query:        "search term",
			idSearchMode: "tail_symbol",
			wantContains: []string{`anyofterms(summary,`, `anyofterms(tail_symbol,`},
		},
		{
			name:         "multiple_fields",
			fields:       []string{"summary", "content", "docstring"},
			query:        "myquery",
			idSearchMode: "tail_symbol",
			wantContains: []string{`anyofterms(summary,`, `anyofterms(content,`, `anyofterms(docstring,`, `anyofterms(tail_symbol,`},
		},
		{
			name:         "exact_full_id_mode",
			fields:       []string{"summary"},
			query:        "foo::Bar",
			idSearchMode: "exact_full_id",
			wantContains: []string{`eq(id, "foo::Bar")`, `anyofterms(summary,`},
		},
		{
			name:    "empty_query_returns_error",
			fields:  []string{"summary"},
			query:   "",
			wantErr: true,
		},
		{
			name:    "whitespace_only_query_returns_error",
			fields:  []string{"summary"},
			query:   "   ",
			wantErr: true,
		},
		{
			name:         "empty_field_names_skipped",
			fields:       []string{"", "  ", "summary"},
			query:        "test",
			idSearchMode: "tail_symbol",
			wantContains: []string{`anyofterms(summary,`},
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, err := BuildKeywordFilter(tc.fields, tc.query, tc.idSearchMode)
			if tc.wantErr {
				if err == nil {
					t.Errorf("BuildKeywordFilter(%v, %q, %q) expected error, got nil",
						tc.fields, tc.query, tc.idSearchMode)
				}
				return
			}
			if err != nil {
				t.Fatalf("BuildKeywordFilter(%v, %q, %q) unexpected error: %v",
					tc.fields, tc.query, tc.idSearchMode, err)
			}
			for _, want := range tc.wantContains {
				if !strings.Contains(got, want) {
					t.Errorf("BuildKeywordFilter output %q, expected to contain %q", got, want)
				}
			}
		})
	}
}

// TestKeywordSearchQuery_Variants_ReturnsExpected verifies that KeywordSearchQuery
// produces a DQL query string with the expected structural elements.
func TestKeywordSearchQuery_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: "main"}
	emptyRef := core.ArtifactRef{}
	cases := []struct {
		name           string
		nodeType       string
		queryFilter    string
		modeFilter     string
		repoRef        core.ArtifactRef
		snapshot       int64
		limit          int
		includeSummary bool
		wantContains   []string
		wantAbsent     []string
	}{
		{
			name:           "scoped_with_summary",
			nodeType:       "code.Block",
			queryFilter:    `anyofterms(summary, "foo")`,
			modeFilter:     `eq(visibility, "public")`,
			repoRef:        ref,
			snapshot:       0,
			limit:          10,
			includeSummary: true,
			wantContains:   []string{"results(func: type(code.Block), first: 10)", "summary", `eq(artifact_ref,`, `eq(branch,`},
		},
		{
			name:           "scoped_without_summary",
			nodeType:       "code.Block",
			queryFilter:    "",
			modeFilter:     "",
			repoRef:        ref,
			snapshot:       0,
			limit:          5,
			includeSummary: false,
			wantContains:   []string{"results(func: type(code.Block), first: 5)", `eq(artifact_ref,`},
			wantAbsent:     []string{"\n    summary"},
		},
		{
			name:           "unscoped_latest_version",
			nodeType:       "code.Package",
			queryFilter:    "",
			modeFilter:     "",
			repoRef:        emptyRef,
			snapshot:       0,
			limit:          20,
			includeSummary: false,
			wantContains:   []string{"results(func: type(code.Package), first: 20)", "snapshot_end"},
		},
		{
			name:           "with_mode_filter_applied",
			nodeType:       "code.Block",
			queryFilter:    "",
			modeFilter:     `NOT eq(is_test, true)`,
			repoRef:        emptyRef,
			snapshot:       0,
			limit:          10,
			includeSummary: false,
			wantContains:   []string{`NOT eq(is_test, true)`},
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := KeywordSearchQuery(tc.nodeType, tc.queryFilter, tc.modeFilter, tc.repoRef, tc.snapshot, tc.limit, tc.includeSummary)
			for _, want := range tc.wantContains {
				if !strings.Contains(got, want) {
					t.Errorf("KeywordSearchQuery output missing %q:\n%s", want, got)
				}
			}
			for _, absent := range tc.wantAbsent {
				if strings.Contains(got, absent) {
					t.Errorf("KeywordSearchQuery output unexpectedly contains %q:\n%s", absent, got)
				}
			}
		})
	}
}

// TestBuildVectorSearchRoot_Variants_ReturnsExpected verifies that BuildVectorSearchRoot
// returns the expected DQL root block.
func TestBuildVectorSearchRoot_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	ref := core.ArtifactRef{ArtifactID: "github.com/foo/bar", Branch: ""}
	cases := []struct {
		name         string
		rootName     string
		nodeType     string
		predicate    string
		modeFilter   string
		repoRef      core.ArtifactRef
		snapshot     int64
		limit        int
		vector       []float32
		wantContains []string
		wantErr      bool
	}{
		{
			name:         "valid_scoped",
			rootName:     "results",
			nodeType:     "code.Block",
			predicate:    "summary_embedding",
			modeFilter:   "",
			repoRef:      ref,
			snapshot:     0,
			limit:        5,
			vector:       []float32{0.1, 0.2, 0.3},
			wantContains: []string{"results(func: similar_to(summary_embedding,", `eq(artifact_ref,`},
		},
		{
			name:         "valid_unscoped",
			rootName:     "alt",
			nodeType:     "code.Block",
			predicate:    "content_embedding",
			modeFilter:   "",
			repoRef:      core.ArtifactRef{},
			snapshot:     0,
			limit:        10,
			vector:       []float32{0.5},
			wantContains: []string{"alt(func: similar_to(content_embedding,", "snapshot_end"},
		},
		{
			name:      "empty_vector_returns_error",
			rootName:  "results",
			nodeType:  "code.Block",
			predicate: "summary_embedding",
			repoRef:   core.ArtifactRef{},
			limit:     10,
			vector:    []float32{},
			wantErr:   true,
		},
		{
			name:      "empty_node_type_returns_error",
			rootName:  "results",
			nodeType:  "  ",
			predicate: "summary_embedding",
			repoRef:   core.ArtifactRef{},
			limit:     10,
			vector:    []float32{0.1},
			wantErr:   true,
		},
		{
			name:         "with_mode_filter",
			rootName:     "results",
			nodeType:     "code.Block",
			predicate:    "summary_embedding",
			modeFilter:   `eq(visibility, "public")`,
			repoRef:      core.ArtifactRef{},
			snapshot:     0,
			limit:        5,
			vector:       []float32{0.1, 0.2},
			wantContains: []string{`eq(visibility, "public")`},
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, err := BuildVectorSearchRoot(tc.rootName, tc.nodeType, tc.predicate, tc.modeFilter, tc.repoRef, tc.snapshot, tc.limit, tc.vector)
			if tc.wantErr {
				if err == nil {
					t.Errorf("BuildVectorSearchRoot expected error, got nil with output: %q", got)
				}
				return
			}
			if err != nil {
				t.Fatalf("BuildVectorSearchRoot unexpected error: %v", err)
			}
			for _, want := range tc.wantContains {
				if !strings.Contains(got, want) {
					t.Errorf("BuildVectorSearchRoot output missing %q:\n%s", want, got)
				}
			}
		})
	}
}

// TestBuildVectorSearchQuery_Variants_ReturnsExpected verifies that BuildVectorSearchQuery
// wraps the root in a top-level DQL block.
func TestBuildVectorSearchQuery_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name         string
		nodeType     string
		predicate    string
		modeFilter   string
		repoRef      core.ArtifactRef
		snapshot     int64
		limit        int
		vector       []float32
		wantContains []string
		wantErr      bool
	}{
		{
			name:         "valid_query_wraps_with_braces",
			nodeType:     "code.Block",
			predicate:    "summary_embedding",
			modeFilter:   "",
			repoRef:      core.ArtifactRef{},
			snapshot:     0,
			limit:        5,
			vector:       []float32{0.1, 0.2},
			wantContains: []string{"{\n  results(func: similar_to(summary_embedding,"},
		},
		{
			name:      "empty_vector_propagates_error",
			nodeType:  "code.Block",
			predicate: "summary_embedding",
			repoRef:   core.ArtifactRef{},
			limit:     5,
			vector:    []float32{},
			wantErr:   true,
		},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got, err := BuildVectorSearchQuery(tc.nodeType, tc.predicate, tc.modeFilter, tc.repoRef, tc.snapshot, tc.limit, tc.vector)
			if tc.wantErr {
				if err == nil {
					t.Errorf("BuildVectorSearchQuery expected error, got nil")
				}
				return
			}
			if err != nil {
				t.Fatalf("BuildVectorSearchQuery unexpected error: %v", err)
			}
			for _, want := range tc.wantContains {
				if !strings.Contains(got, want) {
					t.Errorf("BuildVectorSearchQuery output missing %q:\n%s", want, got)
				}
			}
		})
	}
}

// TestVectorSearchCandidateLimit_Variants_ReturnsExpected verifies that
// VectorSearchCandidateLimit scales correctly for scoped and unscoped cases.
func TestVectorSearchCandidateLimit_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name   string
		limit  int
		scoped bool
		want   int
	}{
		{"zero_scoped", 0, true, 0},
		{"zero_unscoped", 0, false, 0},
		{"negative_scoped", -1, true, -1},
		{"unscoped_no_change", 5, false, 5},
		{"scoped_multiplied", 5, true, 50},
		{"scoped_large", 20, true, 200},
	}
	for _, tc := range cases {
		tc := tc
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			got := VectorSearchCandidateLimit(tc.limit, tc.scoped)
			if got != tc.want {
				t.Errorf("VectorSearchCandidateLimit(%d, %v) = %d, want %d", tc.limit, tc.scoped, got, tc.want)
			}
		})
	}
}
