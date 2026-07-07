package normalize_test

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/service/normalize"
)

func TestNormalizeSearchTypes_Variants_ReturnsExpected(t *testing.T) {
	t.Parallel()

	tests := []struct {
		name      string
		requested []string
		query     string
		queryText string
		vector    []float32
		want      []string
		wantErr   bool
		errSubstr string
	}{
		{
			name:      "empty_requested_keyword_query_infers_keyword",
			requested: nil,
			query:     "some query",
			queryText: "",
			vector:    nil,
			want:      []string{"keyword"},
			wantErr:   false,
		},
		{
			name:      "empty_requested_querytext_infers_vector",
			requested: nil,
			query:     "",
			queryText: "some query text",
			vector:    nil,
			want:      []string{"vector"},
			wantErr:   false,
		},
		{
			name:      "empty_requested_vector_infers_vector",
			requested: nil,
			query:     "",
			queryText: "",
			vector:    []float32{0.1, 0.2},
			want:      []string{"vector"},
			wantErr:   false,
		},
		{
			name:      "empty_requested_both_infers_both",
			requested: nil,
			query:     "some query",
			queryText: "some text",
			vector:    nil,
			want:      []string{"keyword", "vector"},
			wantErr:   false,
		},
		{
			name:      "empty_requested_neither_returns_error",
			requested: nil,
			query:     "",
			queryText: "",
			vector:    nil,
			want:      nil,
			wantErr:   true,
			errSubstr: "search_types are required when query inputs are empty",
		},
		{
			name:      "explicit_valid_list_deduplicates",
			requested: []string{"keyword", "vector", "keyword"},
			query:     "",
			queryText: "",
			vector:    nil,
			want:      []string{"keyword", "vector"},
			wantErr:   false,
		},
		{
			name:      "explicit_valid_list_normalizes_case_and_whitespace",
			requested: []string{"  KEYWORD  ", " Vector "},
			query:     "",
			queryText: "",
			vector:    nil,
			want:      []string{"keyword", "vector"},
			wantErr:   false,
		},
		{
			name:      "unknown_value_returns_error",
			requested: []string{"invalid"},
			query:     "",
			queryText: "",
			vector:    nil,
			want:      nil,
			wantErr:   true,
			errSubstr: "unknown search_type",
		},
		{
			name:      "whitespace_only_entries_produce_empty_list_returns_error",
			requested: []string{"  "},
			query:     "",
			queryText: "",
			vector:    nil,
			want:      nil,
			wantErr:   true,
			errSubstr: "unknown search_type",
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()

			got, err := normalize.NormalizeSearchTypes(tc.requested, tc.query, tc.queryText, tc.vector)

			if tc.wantErr {
				if err == nil {
					t.Fatalf("NormalizeSearchTypes(%v, %q, %q, %v) = nil error; want error containing %q",
						tc.requested, tc.query, tc.queryText, tc.vector, tc.errSubstr)
				}
				if tc.errSubstr != "" {
					if !containsSubstr(err.Error(), tc.errSubstr) {
						t.Errorf("error %q does not contain expected substring %q", err.Error(), tc.errSubstr)
					}
				}
				return
			}

			if err != nil {
				t.Fatalf("NormalizeSearchTypes(%v, %q, %q, %v) returned unexpected error: %v",
					tc.requested, tc.query, tc.queryText, tc.vector, err)
			}

			if len(got) != len(tc.want) {
				t.Fatalf("NormalizeSearchTypes(...) = %v (len %d); want %v (len %d)",
					got, len(got), tc.want, len(tc.want))
			}

			for i, v := range got {
				if v != tc.want[i] {
					t.Errorf("result[%d] = %q; want %q", i, v, tc.want[i])
				}
			}
		})
	}
}

// containsSubstr is a helper to avoid importing strings in test.
func containsSubstr(s, sub string) bool {
	if len(sub) == 0 {
		return true
	}
	if len(s) < len(sub) {
		return false
	}
	for i := 0; i <= len(s)-len(sub); i++ {
		if s[i:i+len(sub)] == sub {
			return true
		}
	}
	return false
}
