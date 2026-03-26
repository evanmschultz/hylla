package dgraph

import (
	"fmt"
	"slices"
	"testing"
)

// TestLoadEnrichmentInputsChunked_SplitsAndMerges verifies large ID lists are loaded in bounded chunks and merged.
func TestLoadEnrichmentInputsChunked_SplitsAndMerges(t *testing.T) {
	t.Parallel()

	ids := []string{"a", "b", "c", "d", "e"}
	var chunks [][]string
	got, err := loadEnrichmentInputsChunked(ids, 2, func(chunk []string) (map[string]string, error) {
		chunks = append(chunks, append([]string(nil), chunk...))
		out := make(map[string]string, len(chunk))
		for _, id := range chunk {
			out[id] = "value-" + id
		}
		return out, nil
	})
	if err != nil {
		t.Fatalf("loadEnrichmentInputsChunked: %v", err)
	}

	wantChunks := [][]string{{"a", "b"}, {"c", "d"}, {"e"}}
	if !slices.EqualFunc(chunks, wantChunks, slices.Equal) {
		t.Fatalf("chunks = %#v, want %#v", chunks, wantChunks)
	}
	for _, id := range ids {
		if got[id] != "value-"+id {
			t.Fatalf("merged[%q] = %q, want %q", id, got[id], "value-"+id)
		}
	}
}

// TestLoadEnrichmentInputsChunked_PropagatesLoaderError verifies chunk loader failures are returned immediately.
func TestLoadEnrichmentInputsChunked_PropagatesLoaderError(t *testing.T) {
	t.Parallel()

	_, err := loadEnrichmentInputsChunked([]string{"a", "b", "c"}, 2, func(chunk []string) (map[string]string, error) {
		return nil, fmt.Errorf("boom-%s", chunk[0])
	})
	if err == nil {
		t.Fatal("expected loader error")
	}
	if got, want := err.Error(), "boom-a"; got != want {
		t.Fatalf("error = %q, want %q", got, want)
	}
}

// TestLoadEnrichmentInputsChunked_SanitizesIDs verifies blank and duplicate IDs do not widen loader queries.
func TestLoadEnrichmentInputsChunked_SanitizesIDs(t *testing.T) {
	t.Parallel()

	var chunks [][]string
	got, err := loadEnrichmentInputsChunked([]string{" ", "a", "a", "", "b "}, 2, func(chunk []string) (map[string]string, error) {
		chunks = append(chunks, append([]string(nil), chunk...))
		out := make(map[string]string, len(chunk))
		for _, id := range chunk {
			out[id] = "value-" + id
		}
		return out, nil
	})
	if err != nil {
		t.Fatalf("loadEnrichmentInputsChunked: %v", err)
	}

	wantChunks := [][]string{{"a", "b"}}
	if !slices.EqualFunc(chunks, wantChunks, slices.Equal) {
		t.Fatalf("chunks = %#v, want %#v", chunks, wantChunks)
	}
	if len(got) != 2 || got["a"] != "value-a" || got["b"] != "value-b" {
		t.Fatalf("merged = %#v", got)
	}
}
