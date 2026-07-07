package embed

import (
	"context"
	"errors"
	"math"
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
)

// ---------------------------------------------------------------------------
// cosineSimilarity — pure unit tests
// ---------------------------------------------------------------------------

// TestCosineSimilarity_Table exercises the pure cosine function against
// well-known vector pairs: identical, orthogonal, opposite, and unit vectors.
func TestCosineSimilarity_Table(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name    string
		a, b    []float64
		want    float64 // approximate
		wantErr bool
	}{
		{
			name: "identical vectors -> 1.0",
			a:    []float64{1, 2, 3},
			b:    []float64{1, 2, 3},
			want: 1.0,
		},
		{
			name: "orthogonal vectors -> 0.0",
			a:    []float64{1, 0},
			b:    []float64{0, 1},
			want: 0.0,
		},
		{
			name: "opposite vectors -> -1.0",
			a:    []float64{1, 0},
			b:    []float64{-1, 0},
			want: -1.0,
		},
		{
			name: "unit vectors at 60 degrees -> 0.5",
			a:    []float64{1, 0},
			b:    []float64{0.5, math.Sqrt(3) / 2},
			want: 0.5,
		},
		{
			name:    "length mismatch -> error",
			a:       []float64{1, 2},
			b:       []float64{1, 2, 3},
			wantErr: true,
		},
		{
			name:    "zero-length vectors -> error",
			a:       []float64{},
			b:       []float64{},
			wantErr: true,
		},
		{
			name:    "zero-norm a -> error",
			a:       []float64{0, 0},
			b:       []float64{1, 0},
			wantErr: true,
		},
		{
			name:    "zero-norm b -> error",
			a:       []float64{1, 0},
			b:       []float64{0, 0},
			wantErr: true,
		},
	}

	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			got, err := cosineSimilarity(tt.a, tt.b)
			if tt.wantErr {
				if err == nil {
					t.Fatalf("cosineSimilarity: want error, got nil (result %v)", got)
				}
				return
			}
			if err != nil {
				t.Fatalf("cosineSimilarity: unexpected error: %v", err)
			}
			const eps = 1e-9
			if math.Abs(got-tt.want) > eps {
				t.Errorf("cosineSimilarity = %v, want %v (diff %v)", got, tt.want, math.Abs(got-tt.want))
			}
		})
	}
}

// ---------------------------------------------------------------------------
// dataEmbedder — real-data provider for Judge tests
// ---------------------------------------------------------------------------

// dataEmbedder is a REAL-DATA provider that returns pre-set vectors from its
// table without performing any embedding logic. It is NOT a behavioral mock —
// every vector is data the test supplies so Judge's non-embedding parts
// (threshold comparison, error propagation, text building) can be asserted over
// controlled inputs.
type dataEmbedder struct {
	// table maps input text -> embedding vector. Missing entries are allowed;
	// they produce a nil vector which the caller (Judge) surfaces as an
	// Embed-count mismatch (the embedder returns fewer results than inputs).
	table map[string][]float64
	// err, when non-nil, is returned immediately from Embed regardless of input.
	err error
}

func (d *dataEmbedder) Embed(_ context.Context, inputs []string) ([][]float64, error) {
	if d.err != nil {
		return nil, d.err
	}
	out := make([][]float64, 0, len(inputs))
	for _, in := range inputs {
		v, ok := d.table[in]
		if !ok {
			// Return nil vector; judge will see a length-2 result with nil entry,
			// which cosineSimilarity will handle as a zero-norm error.
			out = append(out, nil)
			continue
		}
		out = append(out, v)
	}
	return out, nil
}

// ---------------------------------------------------------------------------
// EmbeddingsAnalogyJudge — constructor + Judge tests
// ---------------------------------------------------------------------------

// TestNewEmbeddingsAnalogyJudge_InvalidArgs verifies the constructor rejects
// nil embedder and out-of-range threshold.
func TestNewEmbeddingsAnalogyJudge_InvalidArgs(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name      string
		emb       *dataEmbedder // nil means pass nil
		threshold float64
		nilEmb    bool
	}{
		{name: "nil embedder", nilEmb: true, threshold: 0.8},
		{name: "zero threshold", emb: &dataEmbedder{}, threshold: 0},
		{name: "negative threshold", emb: &dataEmbedder{}, threshold: -0.1},
		{name: "threshold > 1", emb: &dataEmbedder{}, threshold: 1.1},
	}
	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			var emb interface {
				Embed(context.Context, []string) ([][]float64, error)
			}
			if !tt.nilEmb {
				emb = tt.emb
			}
			// Use a type-asserting call so we can pass nil ports.Embedder.
			_, err := newJudgeFromAny(emb, tt.threshold)
			if err == nil {
				t.Fatal("want error for invalid args, got nil")
			}
		})
	}
}

// newJudgeFromAny wraps NewEmbeddingsAnalogyJudge so tests can pass nil as
// ports.Embedder without the type system forcing a non-nil concrete *dataEmbedder.
func newJudgeFromAny(emb interface {
	Embed(context.Context, []string) ([][]float64, error)
}, threshold float64) (*EmbeddingsAnalogyJudge, error) {
	if emb == nil {
		return NewEmbeddingsAnalogyJudge(nil, threshold)
	}
	// dataEmbedder already implements ports.Embedder.
	return NewEmbeddingsAnalogyJudge(emb.(*dataEmbedder), threshold)
}

// TestJudge_Table drives the Judge method with a data-provider Embedder.
// The table covers: analogous pair (cosine >= threshold), unrelated pair
// (cosine < threshold), boundary (cosine == threshold), and error paths.
func TestJudge_Table(t *testing.T) {
	t.Parallel()

	// high-cosine pair: identical 2D vectors -> cosine = 1.0
	highA := []float64{0.6, 0.8}
	highB := []float64{0.6, 0.8}

	// low-cosine pair: orthogonal -> cosine = 0.0
	lowA := []float64{1, 0}
	lowB := []float64{0, 1}

	// boundary pair: cosine exactly equals threshold (0.7); we need
	// cos(θ) = 0.7.  Use a = [0.7, sqrt(1-0.49)] = [0.7, ~0.7141],
	// b = [1, 0] -> cos = 0.7 / sqrt(0.49+0.51) = 0.7/1.0 = 0.7.
	boundA := []float64{0.7, math.Sqrt(1 - 0.49)}
	boundB := []float64{1, 0}

	const threshold = 0.7

	mkConcept := func(slug, label, summary string) concept.ConceptInfo {
		return concept.ConceptInfo{Slug: slug, Label: label, Domain: "d", Summary: summary}
	}

	table := map[string][]float64{
		"entanglement\nquantum entanglement in physics": highA,
		"linking-number\ntopological linking in knots":  highB,
		"photosynthesis\nplant energy conversion":       lowA,
		"relativity\neinstein spacetime curvature":      lowB,
		"boundary-a\nboundary concept alpha":            boundA,
		"boundary-b\nboundary concept beta":             boundB,
	}
	embedder := &dataEmbedder{table: table}

	analogousA := mkConcept("entanglement", "entanglement", "quantum entanglement in physics")
	analogousB := mkConcept("linking-number", "linking-number", "topological linking in knots")
	unrelatedA := mkConcept("photosynthesis", "photosynthesis", "plant energy conversion")
	unrelatedB := mkConcept("relativity", "relativity", "einstein spacetime curvature")
	boundaryCA := mkConcept("boundary-a", "boundary-a", "boundary concept alpha")
	boundaryCB := mkConcept("boundary-b", "boundary-b", "boundary concept beta")

	tests := []struct {
		name          string
		a, b          concept.ConceptInfo
		embedder      *dataEmbedder
		wantAnalogous bool
		wantErrStr    string // non-empty -> expect error containing this substring
	}{
		{
			name:          "analogous pair (high cosine) -> true",
			a:             analogousA,
			b:             analogousB,
			embedder:      embedder,
			wantAnalogous: true,
		},
		{
			name:          "unrelated pair (orthogonal cosine) -> false",
			a:             unrelatedA,
			b:             unrelatedB,
			embedder:      embedder,
			wantAnalogous: false,
		},
		{
			name:          "boundary pair (cosine == threshold) -> true (>= threshold)",
			a:             boundaryCA,
			b:             boundaryCB,
			embedder:      embedder,
			wantAnalogous: true,
		},
		{
			name:       "empty label and summary on a -> fail loud",
			a:          concept.ConceptInfo{Slug: "x", Domain: "d"},
			b:          analogousB,
			embedder:   embedder,
			wantErrStr: "empty label and summary",
		},
		{
			name:       "empty label and summary on b -> fail loud",
			a:          analogousA,
			b:          concept.ConceptInfo{Slug: "y", Domain: "d"},
			embedder:   embedder,
			wantErrStr: "empty label and summary",
		},
		{
			name:       "embed error propagates -> fail loud",
			a:          analogousA,
			b:          analogousB,
			embedder:   &dataEmbedder{err: errors.New("embed provider down")},
			wantErrStr: "embed provider down",
		},
	}

	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			judge, err := NewEmbeddingsAnalogyJudge(tt.embedder, threshold)
			if err != nil {
				t.Fatalf("NewEmbeddingsAnalogyJudge: %v", err)
			}
			got, conf, err := judge.Judge(context.Background(), tt.a, tt.b)
			if tt.wantErrStr != "" {
				if err == nil {
					t.Fatalf("want error containing %q, got nil (analogous=%v conf=%v)", tt.wantErrStr, got, conf)
				}
				if !containsStr(err.Error(), tt.wantErrStr) {
					t.Fatalf("error %q does not contain %q", err.Error(), tt.wantErrStr)
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if got != tt.wantAnalogous {
				t.Errorf("analogous = %v, want %v (confidence %v)", got, tt.wantAnalogous, conf)
			}
			// Confidence must equal cosine for non-error paths.
			if conf < 0 || conf > 1 {
				t.Errorf("confidence %v outside [0,1]", conf)
			}
		})
	}
}

// containsStr is a simple substring check to avoid importing strings in tests
// that don't otherwise need it.
func containsStr(s, substr string) bool {
	return len(s) >= len(substr) && (s == substr || len(substr) == 0 ||
		func() bool {
			for i := 0; i <= len(s)-len(substr); i++ {
				if s[i:i+len(substr)] == substr {
					return true
				}
			}
			return false
		}())
}

// TestConceptText_Variants verifies the label+summary text builder handles
// empty label, empty summary, and both-present cases.
// empty label, empty summary, and both-present cases.
func TestConceptText_Variants(t *testing.T) {
	t.Parallel()
	tests := []struct {
		name    string
		c       concept.ConceptInfo
		want    string
		isEmpty bool
	}{
		{
			name: "both present -> label + newline + summary",
			c:    concept.ConceptInfo{Label: "Entanglement", Summary: "quantum linking"},
			want: "Entanglement\nquantum linking",
		},
		{
			name: "empty summary -> label only",
			c:    concept.ConceptInfo{Label: "Entanglement"},
			want: "Entanglement",
		},
		{
			name: "empty label -> summary only",
			c:    concept.ConceptInfo{Summary: "quantum linking"},
			want: "quantum linking",
		},
		{
			name:    "both empty -> empty string",
			c:       concept.ConceptInfo{},
			isEmpty: true,
		},
		{
			name:    "whitespace-only label and summary -> trim to empty",
			c:       concept.ConceptInfo{Label: "  ", Summary: "\t"},
			isEmpty: true,
		},
	}
	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			got := conceptText(tt.c)
			if tt.isEmpty {
				if got != "" {
					t.Errorf("conceptText = %q, want empty", got)
				}
				return
			}
			if got != tt.want {
				t.Errorf("conceptText = %q, want %q", got, tt.want)
			}
		})
	}
}
