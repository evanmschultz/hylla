package concept

import "sync"

// MemSlugRegistry is a deterministic, first-writer-wins in-memory SlugRegistry.
//
// Why this exists: per §6.9 and §1.1.18, a concept slug must be
// stable-on-first-encounter — re-runs over the same artifact must yield
// identical slugs even if the LLM relabels a concept between runs. Within a
// single ingest run, the LLM may emit slightly different phrasings for the
// same concept; the registry collapses them to the slug minted on first
// encounter. It is concurrency-safe via a mutex.
//
// Why in-memory, not persistent: a deterministic slugify of a stable label is
// already cross-run-stable (same label → same slug), so this cache only needs
// to stabilize WITHIN a run. A DGraph-backed persistent registry is a follow-up
// per §1.1.18.
//
// NewMemSlugRegistry is the public constructor; use it rather than struct
// literals so the mutex and map are always initialized.
type MemSlugRegistry struct {
	mu   sync.Mutex
	seen map[string]string
}

// NewMemSlugRegistry constructs an empty, ready-to-use MemSlugRegistry. The
// returned value satisfies SlugRegistry and is safe for concurrent use.
func NewMemSlugRegistry() *MemSlugRegistry {
	return &MemSlugRegistry{seen: make(map[string]string)}
}

// Resolve implements SlugRegistry. On first encounter for key it slugifies
// candidate, records the result, and returns it; on a repeat it returns the
// previously-recorded slug, ignoring candidate (first-writer-wins). The
// returned slug is the deterministic §6.9 slugify of the FIRST candidate seen,
// so it is stable across repeated calls for the same key within a run.
func (r *MemSlugRegistry) Resolve(key, candidate string) string {
	r.mu.Lock()
	defer r.mu.Unlock()
	if got, ok := r.seen[key]; ok {
		return got
	}
	s := slugify(candidate)
	r.seen[key] = s
	return s
}
