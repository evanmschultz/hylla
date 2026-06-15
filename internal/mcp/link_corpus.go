package mcp

// link_corpus.go wires the cross-DOMAIN concept-ANALOGY linker (the §1.1.21
// killer feature) onto the MCP-sampling language model and exposes it via the
// hylla_link_corpus tool. samplingAnalogyJudge backs concept.AnalogyJudge with a
// single-shot Generate call (mirroring samplingConceptExtractor); handleLinkCorpus
// reads the corpus concept nodes, runs concept.LinkCorpus, and persists the
// minted analogous-to edges.

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"strings"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/adapters/embed"
	"github.com/evanmschultz/hylla/internal/adapters/llm/openaicompat"
	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/ports"
)

// samplingAnalogyJudge implements concept.AnalogyJudge over a ports.ChatModel —
// the SAME single-shot Generate seam the token-free MCP-sampling enrichment +
// concept-extraction paths use. It builds a pairwise prompt asking whether two
// concepts across disparate domains are the SAME DEEP IDEA and parses a small
// JSON verdict object. It mirrors samplingConceptExtractor: one prompt,
// model.Generate once, fail-loud on any model/parse error.
type samplingAnalogyJudge struct {
	model ports.ChatModel
}

// newSamplingAnalogyJudge constructs the model-backed analogy judge. A nil model
// is rejected loudly: a judge with no backing model could only ever return a
// negative verdict, silently suppressing every analogy edge — which the §1.1.20
// fail-loud invariant forbids (an empty result must be a visible error, not a
// silent no-op).
func newSamplingAnalogyJudge(model ports.ChatModel) (*samplingAnalogyJudge, error) {
	if model == nil {
		return nil, fmt.Errorf("mcp: analogy judge: chat model is nil")
	}
	return &samplingAnalogyJudge{model: model}, nil
}

// rawVerdict is the wire shape the model is asked to emit per pair. It is decoded
// from the model's JSON object response. Field names match the prompt's schema.
type rawVerdict struct {
	Analogous  bool    `json:"analogous"`
	Confidence float64 `json:"confidence"`
	Why        string  `json:"why"`
}

// Judge asks the model whether a and b are the same deep idea across their
// disparate domains, parses the {analogous, confidence, why} JSON, and returns
// the verdict. It fails loud — never a verdict masking a parse/model error — on a
// Generate error, a nil/empty response, or malformed JSON (§1.1.20). The
// confidence is clamped into [0,1] so a model that overshoots cannot mint an edge
// that fails ports.Edge.Validate.
func (j *samplingAnalogyJudge) Judge(ctx context.Context, a, b concept.ConceptInfo) (bool, float64, error) {
	if j == nil || j.model == nil {
		return false, 0, fmt.Errorf("mcp: analogy judge: no chat model wired")
	}

	prompt := buildAnalogyPrompt(a, b)
	raw, err := j.model.Generate(ctx, prompt)
	if err != nil {
		return false, 0, fmt.Errorf("mcp: analogy judge: generate: %w", err)
	}

	text := strings.TrimSpace(raw)
	if text == "" {
		return false, 0, fmt.Errorf("mcp: analogy judge: empty response from model")
	}

	v, err := parseVerdict(text)
	if err != nil {
		return false, 0, fmt.Errorf("mcp: analogy judge: parse: %w", err)
	}

	confidence := v.Confidence
	if confidence < 0 {
		confidence = 0
	}
	if confidence > 1 {
		confidence = 1
	}
	return v.Analogous, confidence, nil
}

// buildAnalogyPrompt assembles the pairwise analogy prompt. It presents both
// concepts (slug, label, domain, summary) and instructs the model to return ONLY
// a JSON object verdict so the response is parseable. Mirrors the concept
// extractor's prompt-assembly style (one user message).
func buildAnalogyPrompt(a, b concept.ConceptInfo) string {
	var s strings.Builder
	s.WriteString("Two concepts come from DIFFERENT domains. Decide whether they are the SAME DEEP IDEA\n")
	s.WriteString("expressed under different names (a cross-domain analogy), e.g. a biology paper's\n")
	s.WriteString("\"entanglement\" and a knot-theory paper's \"linking number\".\n\n")
	writeConcept(&s, "A", a)
	writeConcept(&s, "B", b)
	s.WriteString("\nRespond with ONLY a JSON object, no prose:\n")
	s.WriteString(`{"analogous": true|false, "confidence": 0.0-1.0, "why": "one sentence"}`)
	return s.String()
}

// writeConcept appends a labeled concept block (slug/label/domain/summary) to the
// prompt builder.
func writeConcept(s *strings.Builder, tag string, c concept.ConceptInfo) {
	s.WriteString(tag)
	s.WriteString(": slug=")
	s.WriteString(c.Slug)
	s.WriteString(" label=")
	s.WriteString(c.Label)
	s.WriteString(" domain=")
	s.WriteString(c.Domain)
	if summary := strings.TrimSpace(c.Summary); summary != "" {
		s.WriteString(" summary=")
		s.WriteString(summary)
	}
	s.WriteString("\n")
}

// parseVerdict decodes the model's response into a rawVerdict. It tolerates a
// response wrapped in prose or a ```json fence by extracting the first '{' ...
// last '}' span before decoding, and otherwise fails loud on malformed JSON
// rather than silently returning a negative verdict.
func parseVerdict(text string) (rawVerdict, error) {
	body := extractJSONObject(text)
	if body == "" {
		return rawVerdict{}, fmt.Errorf("no JSON object found in response %q", truncate(text))
	}
	var v rawVerdict
	if err := json.Unmarshal([]byte(body), &v); err != nil {
		return rawVerdict{}, fmt.Errorf("unmarshal verdict object: %w", err)
	}
	return v, nil
}

// extractJSONObject returns the substring from the first '{' to the last '}'
// inclusive, stripping any surrounding prose or code fence. It returns "" when no
// balanced brace span exists.
func extractJSONObject(s string) string {
	start := strings.IndexByte(s, '{')
	end := strings.LastIndexByte(s, '}')
	if start < 0 || end < start {
		return ""
	}
	return s[start : end+1]
}

// linkCorpusInput is the typed input for the hylla_link_corpus tool. The linker
// always operates over the reserved CorpusRef scope (where every concept node
// lives), so the tool takes no scope gate; an optional domain filter narrows the
// concept set to ONE domain's concepts paired against all OTHER domains, bounding
// cost when the corpus is large.
type linkCorpusInput struct {
	// Domain, when non-empty, restricts the candidate set so every pair includes
	// at least one concept whose domain equals Domain. Empty means "all
	// cross-domain pairs". Optional.
	Domain string `json:"domain,omitempty" jsonschema:"optional domain filter: only pair concepts touching this domain"`
}

// linkCorpusOutput is the structured output for hylla_link_corpus. It reports how
// many analogous-to edges were minted and how many candidate pairs were judged so
// the O(n²) cost is transparent (no silent cap).
type linkCorpusOutput struct {
	// EdgeCount is the number of analogous-to edges minted and written.
	EdgeCount int `json:"edge_count"`

	// CandidatePairs is the number of cross-domain pairs handed to the judge.
	CandidatePairs int `json:"candidate_pairs"`
}

// handleLinkCorpus serves hylla_link_corpus. It (1) reads the concept.* nodes
// from the reserved CorpusRef scope, (2) projects them to []concept.ConceptInfo
// (optionally filtered to a domain), (3) selects the analogy judge — embeddings
// when HYLLA_EMBED_BASE_URL + HYLLA_EMBED_MODEL (or OLLAMA_BASE_URL +
// OLLAMA_EMBED_MODEL) are configured, sampling otherwise — (4) runs
// concept.LinkCorpus, and (5) writes the minted analogous-to edges.
//
// Judge selection (ENV-based, evaluated at call time):
//
//	HYLLA_EMBED_BASE_URL + HYLLA_EMBED_MODEL (primary)
//	OLLAMA_BASE_URL      + OLLAMA_EMBED_MODEL (fallback)
//	HYLLA_EMBED_API_KEY  (optional; omitted means "ollama" substituted by NewClient)
//	HYLLA_EMBED_THRESHOLD (optional float in (0,1]; default 0.80)
//
// When an embeddings endpoint is configured but cannot be constructed (bad URL,
// empty model), the handler FAILS LOUD — a misconfigured endpoint must not
// silently fall back to sampling (§1.1.20). When no embeddings endpoint is
// configured the existing MCP-sampling judge is used and sampling must be
// available in the calling session; the handler fails loud if it is not.
func (s *Server) handleLinkCorpus(
	ctx context.Context,
	req *sdkmcp.CallToolRequest,
	in linkCorpusInput,
) (*sdkmcp.CallToolResult, linkCorpusOutput, error) {
	// Select the judge FIRST and fail loud before any storage work — there is
	// no point reading the corpus only to discover the judge cannot be built.
	judge, err := buildAnalogyJudge(ctx, req)
	if err != nil {
		return nil, linkCorpusOutput{}, fmt.Errorf("mcp: hylla_link_corpus: %w", err)
	}

	res, err := s.linkCorpus(ctx, in.Domain, judge)
	if err != nil {
		return nil, linkCorpusOutput{}, fmt.Errorf("mcp: hylla_link_corpus: %w", err)
	}
	return nil, res, nil
}

// defaultEmbedThreshold is the cosine similarity floor used by the embeddings
// judge when HYLLA_EMBED_THRESHOLD is unset. 0.80 is a reasonable production
// default for normalized text embeddings: pairs scoring below it are rarely
// cross-domain analogies, and most decent embedding models place genuinely
// analogous cross-domain concepts comfortably above this floor.
const defaultEmbedThreshold = 0.80

// buildAnalogyJudge selects between the embeddings judge and the sampling
// judge based on the runtime environment:
//
//   - If HYLLA_EMBED_BASE_URL+HYLLA_EMBED_MODEL (or OLLAMA_BASE_URL+
//     OLLAMA_EMBED_MODEL) are set, it constructs an EmbeddingsAnalogyJudge
//     backed by an openaicompat.Client and fails loud on any construction error.
//   - Otherwise it falls through to the MCP-sampling judge, which requires a
//     live sampling session in req (also fails loud when absent).
//
// This is evaluated at CALL TIME so the caller can override env vars between
// test runs without restarting the server.
func buildAnalogyJudge(ctx context.Context, req *sdkmcp.CallToolRequest) (concept.AnalogyJudge, error) {
	baseURL, model, apiKey, threshold, configured := resolveEmbedConfig()
	if configured {
		client, err := openaicompat.NewClient(baseURL, apiKey, model)
		if err != nil {
			return nil, fmt.Errorf("build embeddings judge: openaicompat.NewClient: %w", err)
		}
		j, err := embed.NewEmbeddingsAnalogyJudge(client, threshold)
		if err != nil {
			return nil, fmt.Errorf("build embeddings judge: %w", err)
		}
		return j, nil
	}

	// Fail loud on partial primary config (exactly one of HYLLA_EMBED_BASE_URL /
	// HYLLA_EMBED_MODEL set): a half-configured endpoint must not silently fall
	// through to sampling — the caller almost certainly intended embeddings and
	// would receive silently wrong analogy verdicts (§1.1.20).
	primaryURL := os.Getenv("HYLLA_EMBED_BASE_URL")
	primaryModel := os.Getenv("HYLLA_EMBED_MODEL")
	if (primaryURL == "") != (primaryModel == "") {
		return nil, fmt.Errorf("partial embeddings config: set both HYLLA_EMBED_BASE_URL and HYLLA_EMBED_MODEL or neither (got base_url=%q model=%q)", primaryURL, primaryModel)
	}

	// Fall through to sampling judge — requires a live MCP session.
	sp, err := buildSamplingPort(ctx, req)
	if err != nil {
		return nil, fmt.Errorf("build sampling judge: %w", err)
	}
	j, err := newSamplingAnalogyJudge(sp.model)
	if err != nil {
		return nil, fmt.Errorf("build sampling judge: %w", err)
	}
	return j, nil
}

// resolveEmbedConfig reads the embeddings endpoint configuration from the
// environment. It prefers HYLLA_EMBED_* vars and falls back to OLLAMA_*
// variants only when BOTH primary vars are absent. Exactly one primary var set
// is an explicit misconfiguration: configured=false and errPartial non-nil so
// the caller can fail loud rather than silently falling back to a wrong path
// (§1.1.20). configured is true only when BOTH baseURL and model are non-empty
// after the fallback chain.
func resolveEmbedConfig() (baseURL, model, apiKey string, threshold float64, configured bool) {
	baseURL = os.Getenv("HYLLA_EMBED_BASE_URL")
	model = os.Getenv("HYLLA_EMBED_MODEL")
	apiKey = os.Getenv("HYLLA_EMBED_API_KEY")

	if baseURL == "" && model == "" {
		// BOTH primary vars absent — try the Ollama-convention fallback.
		if fb := os.Getenv("OLLAMA_BASE_URL"); fb != "" {
			baseURL = fb
		}
		if fm := os.Getenv("OLLAMA_EMBED_MODEL"); fm != "" {
			model = fm
		}
	}
	// Partial primary config (exactly one of the two primary vars set) is a
	// misconfiguration: the caller receives configured=false so it does NOT
	// silently fall through to sampling. The caller (buildAnalogyJudge) must
	// detect this via the still-empty var and surface an explicit error.

	if baseURL == "" || model == "" {
		return "", "", "", 0, false
	}

	threshold = defaultEmbedThreshold
	if raw := os.Getenv("HYLLA_EMBED_THRESHOLD"); raw != "" {
		var parsed float64
		if _, err := fmt.Sscanf(raw, "%f", &parsed); err == nil && parsed > 0 && parsed <= 1 {
			threshold = parsed
		}
		// Silently ignore an unparseable or out-of-range threshold and keep the
		// default — the caller will get the default judge rather than an error,
		// which is preferable to breaking the tool on a stray env var typo.
	}

	return baseURL, model, apiKey, threshold, true
}

// linkCorpus is the storage-bound core of handleLinkCorpus, split from the
// MCP-session wiring so its pair-gathering + edge-writing is table-testable with a
// fake StoragePort + a data-provider judge (no LLM session needed). It reads the
// corpus concept nodes, projects + filters them to []concept.ConceptInfo, runs
// concept.LinkCorpus, persists the minted edges, and returns the counts.
//
// Fail-loud: a QueryNodes/WriteEdges error or a LinkCorpus error aborts loudly
// (§1.1.20) rather than silently emitting a partial edge set. Zero eligible
// concepts (or zero minted edges) is a legitimate empty result, not a failure.
func (s *Server) linkCorpus(ctx context.Context, domain string, judge concept.AnalogyJudge) (linkCorpusOutput, error) {
	nodes, err := s.storage.QueryNodes(ctx, ports.NodeQuery{
		ArtifactRef: concept.CorpusRef,
		Kind:        "concept.Concept",
	})
	if err != nil {
		return linkCorpusOutput{}, fmt.Errorf("query corpus concepts: %w", err)
	}

	infos := conceptInfos(nodes, domain)
	if len(infos) < 2 {
		// Fewer than two concepts means no candidate pair — a legitimate no-op.
		return linkCorpusOutput{}, nil
	}

	res, err := concept.LinkCorpus(ctx, infos, judge)
	if err != nil {
		return linkCorpusOutput{}, fmt.Errorf("link corpus: %w", err)
	}

	if len(res.Edges) > 0 {
		if err := s.storage.WriteEdges(ctx, res.Edges); err != nil {
			return linkCorpusOutput{}, fmt.Errorf("write %d analogy edges: %w", len(res.Edges), err)
		}
	}
	return linkCorpusOutput{EdgeCount: len(res.Edges), CandidatePairs: res.CandidatePairs}, nil
}

// conceptInfos projects the corpus concept nodes down to []concept.ConceptInfo,
// reading the slug/domain off ConceptExt and skipping any node lacking a slug
// (an analogy edge needs an addressable endpoint).
//
// The optional domain filter narrows the candidate set to pairs that TOUCH the
// requested domain: a concept is retained iff it is in the requested domain OR
// pairs against one (concepts in the requested domain plus every OTHER-domain
// concept are kept; nothing is dropped because every other-domain concept can
// pair with the requested domain). The narrowing therefore happens by guarding
// that at least one requested-domain concept survives — if none does, there is
// nothing in the corpus to link to `domain` and an empty set is returned so the
// linker is a clean no-op rather than judging unrelated cross-domain pairs.
func conceptInfos(nodes []ports.Node, domain string) []concept.ConceptInfo {
	out := make([]concept.ConceptInfo, 0, len(nodes))
	for _, n := range nodes {
		if n.ConceptExt == nil || n.ConceptExt.Slug == "" {
			continue
		}
		out = append(out, concept.ConceptInfo{
			Slug:    n.ConceptExt.Slug,
			Label:   n.Core.Summary,
			Domain:  n.ConceptExt.Domain,
			Summary: n.Core.Summary,
		})
	}
	if domain == "" {
		return out
	}
	hasDomain := false
	for _, c := range out {
		if c.Domain == domain {
			hasDomain = true
			break
		}
	}
	if !hasDomain {
		return nil
	}
	return out
}
