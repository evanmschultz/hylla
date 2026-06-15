package mcp

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"sync"

	fantasyai "charm.land/fantasy"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/ports"
)

// conceptExtractorProvenance labels the provenance segment reported for the
// model-backed concept extractor, mirroring the §4.1.1 "<algo>@<model>" form the
// fantasy enrichment adapter uses. It is informational only: the engine stamps
// the authoritative concept.AlgoProvenance on emitted nodes/edges.
const conceptExtractorProvenance = "concept-extract-mcp-sampling"

// samplingConceptExtractor implements concept.ConceptExtractor over a
// fantasy.LanguageModel — the SAME single-shot Generate seam the token-free
// MCP-sampling enrichment path uses. It deliberately reuses the sampling
// language model rather than opening a second sampling channel: concept
// extraction reasons across the enriched node summaries the very same client
// session just produced (§7.7 token-free).
//
// The call pattern MIRRORS internal/enrich/fantasy.Adapter.Enrich: build a
// single user-message prompt, call model.Generate once, read resp.Content.Text().
// It additionally constrains the model to emit a small JSON array so the
// cross-file concept groups can be parsed back into structured concepts.
type samplingConceptExtractor struct {
	model fantasyai.LanguageModel
}

// newSamplingConceptExtractor constructs the model-backed concept extractor. A
// nil model is rejected loudly: an extractor with no backing model could only
// ever return an empty concept set, which the §1.1.20 fail-loud invariant
// forbids (an empty graph must be a visible error, never a silent no-op).
func newSamplingConceptExtractor(model fantasyai.LanguageModel) (*samplingConceptExtractor, error) {
	if model == nil {
		return nil, fmt.Errorf("mcp: concept extractor: language model is nil")
	}
	return &samplingConceptExtractor{model: model}, nil
}

// rawConcept is the wire shape the model is asked to emit for each concept. It
// is decoded from the model's JSON array response and mapped to a
// concept.ExtractedConcept. Field names match the prompt's documented schema.
type rawConcept struct {
	Label   string   `json:"label"`
	Domain  string   `json:"domain"`
	Sources []string `json:"sources"`
}

// ExtractConcepts builds a cross-file concept-grouping prompt from the enriched
// nodes' summaries, calls the language model once (mirroring the fantasy
// enrichment adapter's single-shot Generate), and parses the JSON response into
// []concept.ExtractedConcept. It fails loud — never a partial/empty set masked
// as success — on a nil model, a Generate error, an empty response, or a parse
// failure (§1.1.20). When there are no enriched nodes to reason over it returns
// an empty set without calling the model (nothing to group).
func (x *samplingConceptExtractor) ExtractConcepts(ctx context.Context, nodes []ports.Node) ([]concept.ExtractedConcept, error) {
	if x == nil || x.model == nil {
		return nil, fmt.Errorf("mcp: concept extractor: no language model wired")
	}
	if len(nodes) == 0 {
		return nil, nil
	}

	prompt := buildConceptPrompt(nodes)
	resp, err := x.model.Generate(ctx, fantasyai.Call{
		Prompt: fantasyai.Prompt{fantasyai.NewUserMessage(prompt)},
	})
	if err != nil {
		return nil, fmt.Errorf("mcp: concept extractor: generate: %w", err)
	}
	if resp == nil {
		return nil, fmt.Errorf("mcp: concept extractor: nil response")
	}

	text := strings.TrimSpace(resp.Content.Text())
	if text == "" {
		return nil, fmt.Errorf("mcp: concept extractor: empty response from model")
	}

	raws, err := parseConcepts(text)
	if err != nil {
		return nil, fmt.Errorf("mcp: concept extractor: parse: %w", err)
	}

	out := make([]concept.ExtractedConcept, 0, len(raws))
	for _, r := range raws {
		out = append(out, concept.ExtractedConcept{
			Label:         r.Label,
			Domain:        r.Domain,
			SourceNodeIDs: r.Sources,
		})
	}
	return out, nil
}

// buildConceptPrompt assembles the cross-file concept-grouping prompt. It lists
// each enriched node's id and summary and instructs the model to return ONLY a
// JSON array of {label, domain, sources} objects so the response is parseable.
// Mirrors the fantasy adapter's prompt-assembly style (one user message).
func buildConceptPrompt(nodes []ports.Node) string {
	var b strings.Builder
	b.WriteString("You are grouping code/doc nodes into cross-file CONCEPTS for a knowledge graph.\n")
	b.WriteString("Each node below has an id and an LLM-generated summary.\n\n")
	for _, n := range nodes {
		summary := strings.TrimSpace(n.Core.Summary)
		if summary == "" {
			continue
		}
		b.WriteString("- id=")
		b.WriteString(n.Core.ID)
		b.WriteString(": ")
		b.WriteString(summary)
		b.WriteString("\n")
	}
	b.WriteString("\nIdentify the recurring concepts expressed across MULTIPLE nodes.\n")
	b.WriteString("Respond with ONLY a JSON array, no prose, where each element is:\n")
	b.WriteString(`{"label": "Human Readable Concept", "domain": "optional/path", "sources": ["nodeId", ...]}`)
	b.WriteString("\nThe sources array lists the ids of the nodes whose summaries express that concept.")
	return b.String()
}

// parseConcepts decodes the model's response into []rawConcept. It tolerates a
// response wrapped in a ```json fence (a common model habit) by extracting the
// first '[' ... last ']' span before decoding, but otherwise fails loud on
// malformed JSON rather than silently returning an empty set.
func parseConcepts(text string) ([]rawConcept, error) {
	body := extractJSONArray(text)
	if body == "" {
		return nil, fmt.Errorf("no JSON array found in response %q", truncate(text))
	}
	var raws []rawConcept
	if err := json.Unmarshal([]byte(body), &raws); err != nil {
		return nil, fmt.Errorf("unmarshal concept array: %w", err)
	}
	return raws, nil
}

// extractJSONArray returns the substring from the first '[' to the last ']'
// inclusive, stripping any surrounding prose or code fence. It returns "" when
// no balanced bracket span exists.
func extractJSONArray(s string) string {
	start := strings.IndexByte(s, '[')
	end := strings.LastIndexByte(s, ']')
	if start < 0 || end < start {
		return ""
	}
	return s[start : end+1]
}

// truncate shortens a string for error messages so a huge model response does
// not flood the log.
func truncate(s string) string {
	const max = 120
	if len(s) <= max {
		return s
	}
	return s[:max] + "…"
}

// memSlugRegistry is a deterministic, first-writer-wins in-memory
// concept.SlugRegistry. The first candidate Resolve sees for a given key wins
// and is reused on every later Resolve of that key, so re-runs over the same
// artifact yield identical slugs even if the model relabels a concept (§6.9,
// §1.1.18 immutability). It is concurrency-safe via a mutex.
//
// why deterministic, not persistent: per §1.1.18 a DGraph-backed registry that
// survives across process restarts is a follow-up. A deterministic slugify of a
// stable label is ALREADY cross-run-stable for stable labels — the same label
// always yields the same slug — so this in-memory cache only needs to stabilize
// WITHIN a run (collapsing the model's intra-run relabelings of one concept).
type memSlugRegistry struct {
	mu   sync.Mutex
	seen map[string]string
}

// newMemSlugRegistry constructs an empty deterministic slug registry.
func newMemSlugRegistry() *memSlugRegistry {
	return &memSlugRegistry{seen: make(map[string]string)}
}

// Resolve returns the slug to use for key. On first encounter it slugifies
// candidate, records it under key, and returns it; on a repeat it returns the
// previously-recorded slug, ignoring candidate (first-writer-wins). The returned
// slug is the deterministic slugify of the FIRST candidate, so it is stable
// across runs for a stable first-seen label.
func (r *memSlugRegistry) Resolve(key, candidate string) string {
	r.mu.Lock()
	defer r.mu.Unlock()
	if got, ok := r.seen[key]; ok {
		return got
	}
	slug := slugifyConcept(candidate)
	r.seen[key] = slug
	return slug
}

// slugifyConcept produces a deterministic §6.9-style canonical slug: lowercase,
// every run of non-alphanumeric bytes collapsed to a single hyphen, leading and
// trailing hyphens trimmed. It mirrors the package-local slugify in
// internal/concept (kept local here so this MCP package does not import that
// engine's unexported helper). An all-punctuation input yields "".
func slugifyConcept(s string) string {
	var b strings.Builder
	prevHyphen := false
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case c >= 'A' && c <= 'Z':
			b.WriteByte(c + ('a' - 'A'))
			prevHyphen = false
		case (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9'):
			b.WriteByte(c)
			prevHyphen = false
		default:
			if !prevHyphen && b.Len() > 0 {
				b.WriteByte('-')
				prevHyphen = true
			}
		}
	}
	return strings.TrimRight(b.String(), "-")
}
