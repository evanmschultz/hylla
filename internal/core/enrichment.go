// Package core holds language-agnostic domain types shared across services.
package core

import "time"

// EnrichmentNodeType identifies which node kind is being summarized.
type EnrichmentNodeType string

const (
	// EnrichmentNodeBlock identifies a code block.
	EnrichmentNodeBlock EnrichmentNodeType = "block"
	// EnrichmentNodePackage identifies a package.
	EnrichmentNodePackage EnrichmentNodeType = "package"
	// EnrichmentNodeProject identifies a project.
	EnrichmentNodeProject EnrichmentNodeType = "project"
)

// EnrichmentModel captures the provenance of an enrichment output.
type EnrichmentModel struct {
	Provider    string  // Provider is the upstream vendor (openai|anthropic).
	Interface   string  // Interface is the integration surface (api|codex|claude_code).
	Model       string  // Model is the specific model name used.
	Version     string  // Version is the model version string, if applicable.
	Temperature float64 // Temperature is the sampling temperature, if applicable.
}

// SummaryRequest provides a prompt payload to an enrichment provider.
type SummaryRequest struct {
	Model       string        // Model selects the provider model name.
	Prompt      string        // Prompt is the rendered prompt text.
	Timeout     time.Duration // Timeout bounds the request duration.
	MaxTokens   int           // MaxTokens is the response token cap.
	Temperature float64       // Temperature controls sampling, if supported.
	RetryMax    int           // RetryMax overrides provider retries (0 uses default, negative disables).
}

// SummaryResult captures a provider summary response.
type SummaryResult struct {
	Text  string // Text is the generated summary.
	Model string // Model is the model name reported by the provider.
}

// EmbeddingRequest provides inputs for vector embedding generation.
type EmbeddingRequest struct {
	Model      string        // Model selects the embedding model name.
	Inputs     []string      // Inputs are the text payloads to embed.
	Dimensions int           // Dimensions is the requested embedding size when supported.
	Timeout    time.Duration // Timeout bounds the request duration.
	RetryMax   int           // RetryMax overrides provider retries (0 uses default, negative disables).
}

// EmbeddingResult captures a provider embedding response.
type EmbeddingResult struct {
	Vectors [][]float32 // Vectors contains one embedding per input.
	Model   string      // Model is the model name reported by the provider.
}

// EnrichmentInput holds the structural data needed to summarize a node.
type EnrichmentInput struct {
	ID                string             // ID is the stable node ID.
	NodeType          EnrichmentNodeType // NodeType distinguishes block/package/project.
	BlockKind         BlockKind          // BlockKind is set for blocks only.
	ParentID          string             // ParentID links to the containing node.
	ReceiverTypeID    string             // ReceiverTypeID links methods to their types.
	VersionStart      int64              // VersionStart is the snapshot this input represents.
	SCCID             string             // SCCID groups blocks in the same strongly connected component.
	Level             int                // Level orders nodes by dependency depth.
	Content           string             // Content is the primary source text for summaries.
	ExternalDocs      map[string]string  // ExternalDocs caches external hover content.
	DepsProject       []string           // DepsProject lists direct internal dependency IDs.
	ChildIDs          []string           // ChildIDs are direct contains edges.
	Summary           string             // Summary holds the current summary (if any).
	SummaryContext    map[string]string  // SummaryContext maps context ID to summary text.
	SummaryContextIDs []string           // SummaryContextIDs records the context IDs used.
}

// EnrichmentSnapshot captures summary data from a prior snapshot.
type EnrichmentSnapshot struct {
	ID                string    // ID is the stable node ID.
	Summary           string    // Summary is the prior summary text.
	SummaryEmbedding  []float32 // SummaryEmbedding is the prior summary vector.
	ContentEmbedding  []float32 // ContentEmbedding is the prior content vector.
	SummaryContextIDs []string  // SummaryContextIDs records the prior context IDs.
	Enriched          bool      // Enriched reports whether the snapshot was enriched.
	EnrichedAt        time.Time // EnrichedAt is when enrichment completed.
	EnrichmentModel   string    // EnrichmentModel is the stored model metadata JSON.
	EnrichmentRunID   string    // EnrichmentRunID is the run that produced the snapshot.
}

// EnrichmentUpdate carries the fields to persist during enrichment.
type EnrichmentUpdate struct {
	RepoRef           RepoRef            // RepoRef scopes the update.
	ID                string             // ID is the stable node ID.
	NodeType          EnrichmentNodeType // NodeType distinguishes block/package/project.
	VersionStart      int64              // VersionStart is the snapshot this update applies to.
	Summary           string             // Summary is the enriched summary text.
	SummaryEmbedding  []float32          // SummaryEmbedding is the vector for the summary.
	ContentEmbedding  []float32          // ContentEmbedding is the vector for the content.
	SummaryContextIDs []string           // SummaryContextIDs records the context IDs used.
	Enriched          bool               // Enriched reports whether enrichment succeeded.
	EnrichedAt        time.Time          // EnrichedAt is when enrichment completed.
	EnrichmentModel   EnrichmentModel    // EnrichmentModel records the provider provenance.
	EnrichmentRunID   string             // EnrichmentRunID ties the update to a run.
}
