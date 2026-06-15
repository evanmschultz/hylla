package concept_test

import (
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
)

func TestNewMemSlugRegistry_FirstWriterWins(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name      string
		calls     [][2]string // (key, candidate) pairs in call order
		wantSlugs []string    // expected return value per call
	}{
		{
			name:      "first encounter slugifies and records",
			calls:     [][2]string{{"forward-only-ingest", "Forward-Only Ingest"}},
			wantSlugs: []string{"forward-only-ingest"},
		},
		{
			name: "repeat key returns first slug ignoring new candidate",
			calls: [][2]string{
				{"forward-only-ingest", "Forward-Only Ingest"},
				{"forward-only-ingest", "A Totally Different Label"},
			},
			wantSlugs: []string{"forward-only-ingest", "forward-only-ingest"},
		},
		{
			name: "distinct keys each mint their own slug",
			calls: [][2]string{
				{"forward-only-ingest", "Forward-Only Ingest"},
				{"scope-gate", "Scope Gate!"},
			},
			wantSlugs: []string{"forward-only-ingest", "scope-gate"},
		},
		{
			name: "empty candidate yields empty slug (passthrough)",
			calls: [][2]string{
				{"empty-key", "!!!"},
			},
			wantSlugs: []string{""},
		},
		{
			name: "second resolve of empty-candidate key returns empty (first wins)",
			calls: [][2]string{
				{"empty-key", "!!!"},
				{"empty-key", "ValidLabel"},
			},
			wantSlugs: []string{"", ""},
		},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			reg := concept.NewMemSlugRegistry()
			for i, call := range tc.calls {
				got := reg.Resolve(call[0], call[1])
				if got != tc.wantSlugs[i] {
					t.Errorf("call %d Resolve(%q, %q) = %q, want %q",
						i, call[0], call[1], got, tc.wantSlugs[i])
				}
			}
		})
	}
}

// TestNewMemSlugRegistry_SatisfiesInterface verifies the promoted production
// type satisfies the SlugRegistry interface at compile time.
func TestNewMemSlugRegistry_SatisfiesInterface(t *testing.T) {
	t.Parallel()
	var _ concept.SlugRegistry = concept.NewMemSlugRegistry()
}
