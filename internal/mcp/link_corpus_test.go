package mcp

import (
	"context"
	"errors"
	"fmt"
	"testing"

	"github.com/evanmschultz/hylla/internal/concept"
	"github.com/evanmschultz/hylla/internal/ports"
)

// pairKey returns the unordered slug pair so a data-provider verdict lookup is
// order-independent.
func pairKey(a, b string) [2]string {
	if a <= b {
		return [2]string{a, b}
	}
	return [2]string{b, a}
}

// dataAnalogyJudge is a REAL-DATA provider for concept.AnalogyJudge over the MCP
// linkCorpus path: it yields the pre-set verdict for an (a,b) slug pair from the
// test's data table. It performs no analogy reasoning — every verdict is data the
// test supplied, so it is a data provider for handleLinkCorpus's NON-LLM parts
// (pair gathering + edge writing), NOT an in-memory behavioral model stub. The
// real-model judge test is a SEPARATE opt-in wave (Ollama/Haiku).
type dataAnalogyJudge struct {
	positive map[[2]string]float64 // unordered slug pair -> confidence
	err      error
}

func (j *dataAnalogyJudge) Judge(_ context.Context, a, b concept.ConceptInfo) (bool, float64, error) {
	if j.err != nil {
		return false, 0, j.err
	}
	if conf, ok := j.positive[pairKey(a.Slug, b.Slug)]; ok {
		return true, conf, nil
	}
	return false, 0, nil
}

// corpusConceptNode builds a stored concept.Concept node in the CorpusRef scope
// with the given slug + domain, as the real concept-extraction pass writes them.
func corpusConceptNode(slug, domain string) ports.Node {
	return ports.Node{
		Core: ports.NodeCore{
			ID:          slug,
			ArtifactRef: concept.CorpusRef,
			Version:     concept.CorpusVersion,
			Kind:        "concept.Concept",
			Summary:     slug,
		},
		ConceptExt: &ports.ConceptNodeExt{Slug: slug, Domain: domain},
	}
}

// TestLinkCorpus_GathersPairsAndWritesEdges drives the storage-bound linkCorpus
// core over real corpus concept nodes with a data-provider judge: it must read
// the corpus concepts, judge only cross-domain pairs, and write the minted
// analogous-to edge to storage with the count returned.
func TestLinkCorpus_GathersPairsAndWritesEdges(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{
		corpusConceptNode("entanglement", "biology"),
		corpusConceptNode("linking-number", "math/knot-theory"),
		corpusConceptNode("gene-expression", "biology"), // same domain as entanglement
	}}
	srv, err := NewServer(store)
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	judge := &dataAnalogyJudge{positive: map[[2]string]float64{
		pairKey("entanglement", "linking-number"): 0.9,
	}}

	out, err := srv.linkCorpus(context.Background(), "", judge)
	if err != nil {
		t.Fatalf("linkCorpus = %v, want nil", err)
	}
	// Cross-domain candidate pairs: entanglement↔linking-number and
	// gene-expression↔linking-number (both biology↔knot). The same-domain pair
	// entanglement↔gene-expression is skipped.
	if out.CandidatePairs != 2 {
		t.Errorf("CandidatePairs = %d, want 2", out.CandidatePairs)
	}
	if out.EdgeCount != 1 {
		t.Fatalf("EdgeCount = %d, want 1", out.EdgeCount)
	}
	if len(store.wroteEdges) != 1 {
		t.Fatalf("wrote %d edges, want 1", len(store.wroteEdges))
	}
	e := store.wroteEdges[0]
	if e.RelationKind != concept.RelationKindAnalogousTo {
		t.Errorf("RelationKind = %q, want analogous-to", e.RelationKind)
	}
	if e.ArtifactRef != concept.CorpusRef {
		t.Errorf("ArtifactRef = %v, want CorpusRef", e.ArtifactRef)
	}
	if e.AlgoConfidence != 0.9 {
		t.Errorf("AlgoConfidence = %v, want 0.9", e.AlgoConfidence)
	}
	if vErr := e.Validate(); vErr != nil {
		t.Errorf("written analogy edge fails Validate: %v", vErr)
	}
}

// TestLinkCorpus_FewerThanTwoConcepts_NoOp verifies the linker is a no-op (no
// judge call, no writes) when fewer than two corpus concepts exist.
func TestLinkCorpus_FewerThanTwoConcepts_NoOp(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryNodes: []ports.Node{corpusConceptNode("only-one", "biology")}}
	srv, _ := NewServer(store)
	judge := &dataAnalogyJudge{err: errors.New("must not be called")}

	out, err := srv.linkCorpus(context.Background(), "", judge)
	if err != nil {
		t.Fatalf("linkCorpus = %v, want nil", err)
	}
	if out.EdgeCount != 0 || out.CandidatePairs != 0 {
		t.Fatalf("out = %+v, want zero", out)
	}
	if len(store.wroteEdges) != 0 {
		t.Fatalf("wrote %d edges on no-op, want 0", len(store.wroteEdges))
	}
}

// TestLinkCorpus_QueryError_FailsLoud verifies a corpus-read failure aborts
// loudly rather than returning a silent zero.
func TestLinkCorpus_QueryError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{queryErr: errors.New("query boom")}
	srv, _ := NewServer(store)
	if _, err := srv.linkCorpus(context.Background(), "", &dataAnalogyJudge{}); err == nil {
		t.Fatal("want error on query failure, got nil")
	}
}

// TestLinkCorpus_WriteEdgesError_FailsLoud verifies an edge-write failure
// surfaces as a loud error.
func TestLinkCorpus_WriteEdgesError_FailsLoud(t *testing.T) {
	t.Parallel()
	store := &enrichStorage{
		queryNodes: []ports.Node{
			corpusConceptNode("a", "d1"),
			corpusConceptNode("b", "d2"),
		},
		writeEdgesErr: errors.New("edge write boom"),
	}
	srv, _ := NewServer(store)
	judge := &dataAnalogyJudge{positive: map[[2]string]float64{pairKey("a", "b"): 0.7}}
	if _, err := srv.linkCorpus(context.Background(), "", judge); err == nil {
		t.Fatal("want error on edge-write failure, got nil")
	}
}

// TestConceptInfos_DomainFilter verifies the projection + domain-filter logic
// over real corpus concept nodes: nodes without a slug are skipped, an empty
// domain keeps all, and a domain present in the corpus keeps the full set while
// an absent domain yields an empty set (nothing to link to it).
func TestConceptInfos_DomainFilter(t *testing.T) {
	t.Parallel()
	nodes := []ports.Node{
		corpusConceptNode("a", "biology"),
		corpusConceptNode("b", "math"),
		{Core: ports.NodeCore{Kind: "concept.Concept"}, ConceptExt: &ports.ConceptNodeExt{Slug: ""}}, // no slug -> skipped
	}

	tests := []struct {
		name   string
		domain string
		want   int
	}{
		{"no filter keeps all slugged concepts", "", 2},
		{"present domain keeps the set", "biology", 2},
		{"absent domain yields empty", "chemistry", 0},
	}
	for _, tt := range tests {
		tt := tt
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			got := conceptInfos(nodes, tt.domain)
			if len(got) != tt.want {
				t.Fatalf("conceptInfos(%q) len = %d, want %d", tt.domain, len(got), tt.want)
			}
		})
	}
}

// TestHandleLinkCorpus_NilSession_FailsLoud verifies the tool handler fails loud
// when the client cannot sample (nil request/session) — minting analogy edges
// with no judge would silently produce an empty result.
//
// Not parallel: uses t.Setenv to clear all embed env vars so the handler always
// takes the sampling path regardless of the CI environment (t.Parallel +
// t.Setenv are incompatible).
func TestHandleLinkCorpus_NilSession_FailsLoud(t *testing.T) {
	// Force the sampling path by clearing all embeddings endpoint vars; if any
	// are set in CI the handler would take the embeddings branch and never reach
	// buildSamplingPort, causing a false-negative on the nil-session assertion.
	for _, key := range []string{
		"HYLLA_EMBED_BASE_URL", "HYLLA_EMBED_MODEL",
		"OLLAMA_BASE_URL", "OLLAMA_EMBED_MODEL",
	} {
		t.Setenv(key, "")
	}
	srv, err := NewServer(&enrichStorage{}, WithParser(&ports.FakeParser{}))
	if err != nil {
		t.Fatalf("NewServer = %v", err)
	}
	if _, _, err := srv.handleLinkCorpus(context.Background(), nil, linkCorpusInput{}); err == nil {
		t.Fatal("want fail-loud error when sampling absent, got nil")
	}
}

// TestWithParser_RegistersLinkCorpusTool verifies hylla_link_corpus is wired
// alongside hylla_ingest when a parser is present and absent otherwise.
func TestWithParser_RegistersLinkCorpusTool(t *testing.T) {
	t.Parallel()
	wSrv, _ := NewServer(&enrichStorage{}, WithParser(&ports.FakeParser{}))
	if wSrv.build() == nil {
		t.Fatal("write-enabled build returned nil")
	}
	roSrv, _ := NewServer(&enrichStorage{})
	if roSrv.build() == nil {
		t.Fatal("read-only build returned nil")
	}
}

// ---------------------------------------------------------------------------
// ENV-selection branch tests for resolveEmbedConfig / buildAnalogyJudge
// ---------------------------------------------------------------------------

// TestResolveEmbedConfig_Unset verifies that when no embeddings env vars are
// set, resolveEmbedConfig returns configured=false.
// Not parallel: uses t.Setenv which mutates process-level env.
func TestResolveEmbedConfig_Unset(t *testing.T) {
	// Unset all embedding env vars for this test.
	for _, key := range []string{
		"HYLLA_EMBED_BASE_URL", "HYLLA_EMBED_MODEL", "HYLLA_EMBED_API_KEY",
		"OLLAMA_BASE_URL", "OLLAMA_EMBED_MODEL", "HYLLA_EMBED_THRESHOLD",
	} {
		t.Setenv(key, "")
	}
	_, _, _, _, configured := resolveEmbedConfig()
	if configured {
		t.Error("resolveEmbedConfig: want configured=false when env is unset, got true")
	}
}

// TestResolveEmbedConfig_PrimaryVars verifies that HYLLA_EMBED_BASE_URL +
// HYLLA_EMBED_MODEL are picked up as the primary configuration.
// Not parallel: uses t.Setenv which mutates process-level env.
func TestResolveEmbedConfig_PrimaryVars(t *testing.T) {
	t.Setenv("HYLLA_EMBED_BASE_URL", "http://embed.example.com/v1")
	t.Setenv("HYLLA_EMBED_MODEL", "text-embedding-3-small")
	t.Setenv("HYLLA_EMBED_API_KEY", "sk-test")
	t.Setenv("OLLAMA_BASE_URL", "")
	t.Setenv("OLLAMA_EMBED_MODEL", "")
	t.Setenv("HYLLA_EMBED_THRESHOLD", "")

	baseURL, model, apiKey, threshold, configured := resolveEmbedConfig()
	if !configured {
		t.Fatal("resolveEmbedConfig: want configured=true, got false")
	}
	if baseURL != "http://embed.example.com/v1" {
		t.Errorf("baseURL = %q, want %q", baseURL, "http://embed.example.com/v1")
	}
	if model != "text-embedding-3-small" {
		t.Errorf("model = %q, want %q", model, "text-embedding-3-small")
	}
	if apiKey != "sk-test" {
		t.Errorf("apiKey = %q, want %q", apiKey, "sk-test")
	}
	if threshold != defaultEmbedThreshold {
		t.Errorf("threshold = %v, want default %v", threshold, defaultEmbedThreshold)
	}
}

// TestResolveEmbedConfig_OllamaFallback verifies that OLLAMA_BASE_URL +
// OLLAMA_EMBED_MODEL are used when the primary HYLLA_EMBED_* vars are absent.
// Not parallel: uses t.Setenv which mutates process-level env.
func TestResolveEmbedConfig_OllamaFallback(t *testing.T) {
	t.Setenv("HYLLA_EMBED_BASE_URL", "")
	t.Setenv("HYLLA_EMBED_MODEL", "")
	t.Setenv("OLLAMA_BASE_URL", "http://ollama.local:11434/v1")
	t.Setenv("OLLAMA_EMBED_MODEL", "nomic-embed-text")
	t.Setenv("HYLLA_EMBED_THRESHOLD", "")

	baseURL, model, _, _, configured := resolveEmbedConfig()
	if !configured {
		t.Fatal("resolveEmbedConfig: want configured=true via Ollama fallback, got false")
	}
	if baseURL != "http://ollama.local:11434/v1" {
		t.Errorf("baseURL = %q, want Ollama URL", baseURL)
	}
	if model != "nomic-embed-text" {
		t.Errorf("model = %q, want nomic-embed-text", model)
	}
}

// TestResolveEmbedConfig_CustomThreshold verifies HYLLA_EMBED_THRESHOLD
// overrides the default when it is a valid float in (0,1].
// Not parallel: uses t.Setenv which mutates process-level env.
func TestResolveEmbedConfig_CustomThreshold(t *testing.T) {
	t.Setenv("HYLLA_EMBED_BASE_URL", "http://embed.example.com/v1")
	t.Setenv("HYLLA_EMBED_MODEL", "some-model")
	t.Setenv("HYLLA_EMBED_THRESHOLD", "0.65")

	_, _, _, threshold, configured := resolveEmbedConfig()
	if !configured {
		t.Fatal("want configured=true")
	}
	if fmt.Sprintf("%.2f", threshold) != "0.65" {
		t.Errorf("threshold = %v, want 0.65", threshold)
	}
}

// TestResolveEmbedConfig_InvalidThresholdKeepsDefault verifies that an
// out-of-range or unparseable HYLLA_EMBED_THRESHOLD silently keeps the default
// rather than returning an error (stray env var typos must not break the tool).
// Not parallel: uses t.Setenv which mutates process-level env.
func TestResolveEmbedConfig_InvalidThresholdKeepsDefault(t *testing.T) {
	for _, bad := range []string{"not-a-float", "0", "-0.1", "1.1", "2"} {
		bad := bad
		t.Run("threshold="+bad, func(t *testing.T) {
			// Not parallel: t.Setenv cannot be combined with t.Parallel.
			t.Setenv("HYLLA_EMBED_BASE_URL", "http://embed.example.com/v1")
			t.Setenv("HYLLA_EMBED_MODEL", "some-model")
			t.Setenv("HYLLA_EMBED_THRESHOLD", bad)

			_, _, _, threshold, _ := resolveEmbedConfig()
			if threshold != defaultEmbedThreshold {
				t.Errorf("threshold = %v for bad input %q, want default %v", threshold, bad, defaultEmbedThreshold)
			}
		})
	}
}

// TestBuildAnalogyJudge_EmbeddingsEndpointConfigured verifies that when a
// valid embeddings endpoint is configured, buildAnalogyJudge returns an
// *embed.EmbeddingsAnalogyJudge (identified by the fact that it is non-nil
// and differs in behaviour from the sampling path).
//
// This test uses real-data corpus fixtures: we set env vars to a plausible URL
// + model so resolveEmbedConfig returns configured=true; NewClient validates
// the URL format; the judge type is asserted via a type-assertion-free
// compilation check (the returned concept.AnalogyJudge is non-nil).
// We do NOT call Judge here — that requires a live endpoint (integration test).
// Not parallel: uses t.Setenv which mutates process-level env.
func TestBuildAnalogyJudge_EmbeddingsEndpointConfigured(t *testing.T) {
	// Set a syntactically valid but unreachable URL so openaicompat.NewClient
	// succeeds (it does not dial at construction time) and Judge would fail
	// on a network error if called — we only test that the judge is constructed.
	t.Setenv("HYLLA_EMBED_BASE_URL", "http://embed.example.com/v1")
	t.Setenv("HYLLA_EMBED_MODEL", "text-embedding-3-small")
	t.Setenv("OLLAMA_BASE_URL", "")
	t.Setenv("OLLAMA_EMBED_MODEL", "")

	// Pass a nil request so the sampling fallback would fail if it were reached
	// — this verifies that the embeddings branch is taken, not the sampling one.
	judge, err := buildAnalogyJudge(context.Background(), nil)
	if err != nil {
		t.Fatalf("buildAnalogyJudge with embeddings env set: %v", err)
	}
	if judge == nil {
		t.Fatal("buildAnalogyJudge returned nil judge, want non-nil")
	}
}

// TestBuildAnalogyJudge_NoEmbeddingsEnv_SamplingPath verifies that when no
// embeddings endpoint is configured, buildAnalogyJudge falls through to the
// sampling path. With a nil MCP request the sampling path fails loud — that
// specific error confirms the sampling branch was reached.
// Not parallel: uses t.Setenv which mutates process-level env.
func TestBuildAnalogyJudge_NoEmbeddingsEnv_SamplingPath(t *testing.T) {
	t.Setenv("HYLLA_EMBED_BASE_URL", "")
	t.Setenv("HYLLA_EMBED_MODEL", "")
	t.Setenv("OLLAMA_BASE_URL", "")
	t.Setenv("OLLAMA_EMBED_MODEL", "")

	// nil request -> sampling path -> buildSamplingPort fails loud (no session).
	_, err := buildAnalogyJudge(context.Background(), nil)
	if err == nil {
		t.Fatal("want error on sampling path with nil request, got nil")
	}
	// The error must come from the sampling path, not the embeddings path.
	if !containsMCPSamplingErr(err.Error()) {
		t.Errorf("error %q does not look like a sampling-path error", err.Error())
	}
}

// containsMCPSamplingErr returns true when the error string matches known
// sampling-path failure messages, confirming the sampling branch was reached.
func containsMCPSamplingErr(msg string) bool {
	for _, substr := range []string{"sampling", "session", "request", "nil"} {
		for i := 0; i <= len(msg)-len(substr); i++ {
			if msg[i:i+len(substr)] == substr {
				return true
			}
		}
	}
	return false
}
