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
	Model       string                  // Model selects the provider model name.
	Prompt      string                  // Prompt is the rendered prompt text.
	Timeout     time.Duration           // Timeout bounds the request duration.
	MaxTokens   int                     // MaxTokens is the response token cap.
	Temperature float64                 // Temperature controls sampling, if supported.
	RetryMax    int                     // RetryMax overrides provider retries (0 uses default, negative disables).
	Schema      *StructuredOutputSchema // Schema requests structured JSON outputs when provided.
}

// SummaryResult captures a provider summary response.
type SummaryResult struct {
	Text      string               // Text is the generated summary.
	Model     string               // Model is the model name reported by the provider.
	Telemetry LLMResponseTelemetry // Telemetry captures provider usage and cost metadata for the call.
}

// StructuredOutputSchema describes a JSON schema payload for structured summary outputs.
type StructuredOutputSchema struct {
	Name        string         // Name labels the schema for provider-side enforcement.
	Description string         // Description documents the schema purpose for the model.
	Properties  map[string]any // Properties defines the JSON object properties.
	Required    []string       // Required lists mandatory property names.
	Strict      bool           // Strict disables additional properties when supported.
}

// JSONSchemaObject builds a JSON schema object for structured output requests.
func (s StructuredOutputSchema) JSONSchemaObject() map[string]any {
	schema := map[string]any{
		"type":       "object",
		"properties": s.Properties,
	}
	if len(s.Required) > 0 {
		schema["required"] = s.Required
	}
	if s.Strict {
		schema["additionalProperties"] = false
	}
	return schema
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
	Vectors   [][]float32          // Vectors contains one embedding per input.
	Model     string               // Model is the model name reported by the provider.
	Telemetry LLMResponseTelemetry // Telemetry captures provider usage and cost metadata for the call.
}

// EnrichmentInput holds the structural data needed to summarize a node.
type EnrichmentInput struct {
	ID                      string             // ID is the stable node ID.
	NodeType                EnrichmentNodeType // NodeType distinguishes block/package/project.
	BlockKind               BlockKind          // BlockKind is set for blocks only.
	ParentID                string             // ParentID links to the containing node.
	ReceiverTypeID          string             // ReceiverTypeID links methods to their types.
	VersionStart            int64              // VersionStart is the snapshot this input represents.
	SCCID                   string             // SCCID groups blocks in the same strongly connected component.
	Level                   int                // Level orders nodes by dependency depth.
	GoVersion               string             // GoVersion captures the effective Go toolchain context for this node.
	Content                 string             // Content is the primary source text for summaries.
	Docstring               string             // Docstring is the parsed doc comment for the node.
	ExternalDocs            map[string]string  // ExternalDocs caches external docstrings.
	DepsProject             []string           // DepsProject lists direct internal dependency IDs.
	DepsPackage             []string           // DepsPackage lists direct package dependency IDs.
	DepsPackageVersions     map[string]string  // DepsPackageVersions maps direct package dependency IDs to module versions.
	DepsStdlib              []string           // DepsStdlib lists standard library dependency imports.
	DepsThirdParty          []string           // DepsThirdParty lists third-party dependency imports.
	DepsThirdPartyVersions  map[string]string  // DepsThirdPartyVersions maps direct third-party imports to module versions.
	ChildIDs                []string           // ChildIDs are raw direct contains edges from structural truth.
	SummaryContextIDs       []string           // SummaryContextIDs is the persisted merged internal summary-context selection for enrichment.
	SummaryChildContextIDs  []string           // SummaryChildContextIDs is the persisted selected child summary-context set.
	SummaryDepProjectIDs    []string           // SummaryDepProjectIDs is the persisted selected internal block dependency summary-context set.
	SummaryDepPackageIDs    []string           // SummaryDepPackageIDs is the persisted selected package dependency summary-context set.
	SummaryDepStdlibIDs     []string           // SummaryDepStdlibIDs is the persisted selected stdlib external-doc context set.
	SummaryDepThirdPartyIDs []string           // SummaryDepThirdPartyIDs is the persisted selected third-party external-doc context set.
	Summary                 string             // Summary holds the current summary (if any).
	SummaryContext          map[string]string  // SummaryContext maps context ID to summary text.
}

// EnrichmentSnapshot captures summary data from a prior snapshot.
type EnrichmentSnapshot struct {
	ID                    string                // ID is the stable node ID.
	Summary               string                // Summary is the prior summary text.
	SummaryEmbedding      []float32             // SummaryEmbedding is the prior summary vector.
	ContentEmbedding      []float32             // ContentEmbedding is the prior content vector.
	DocstringEmbedding    []float32             // DocstringEmbedding is the prior docstring vector.
	SummaryContextIDs     []string              // SummaryContextIDs records the prior context IDs.
	DocstringAccuracy     DocstringAccuracy     // DocstringAccuracy records the docstring accuracy evaluation.
	DocstringCompleteness DocstringCompleteness // DocstringCompleteness records the docstring completeness evaluation.
	ImportantComments     []ImportantComment    // ImportantComments captures structured comment signals.
	ImportantCommentTypes []string              // ImportantCommentTypes lists the indexed comment types.
	Enriched              bool                  // Enriched reports whether the snapshot was enriched.
	EnrichedAt            time.Time             // EnrichedAt is when enrichment completed.
	EnrichmentModel       string                // EnrichmentModel is the stored model metadata JSON.
	EnrichmentRunID       string                // EnrichmentRunID is the run that produced the snapshot.
}

// EnrichmentUpdate carries the fields to persist during enrichment.
type EnrichmentUpdate struct {
	SourceID              string                // SourceID identifies the source container for the node.
	ArtifactRef           ArtifactRef           // ArtifactRef scopes the update.
	ID                    string                // ID is the stable node ID.
	NodeType              EnrichmentNodeType    // NodeType distinguishes block/package/project.
	VersionStart          int64                 // VersionStart is the snapshot this update applies to.
	Summary               string                // Summary is the enriched summary text.
	SummaryEmbedding      []float32             // SummaryEmbedding is the vector for the summary.
	ContentEmbedding      []float32             // ContentEmbedding is the vector for the content.
	DocstringEmbedding    []float32             // DocstringEmbedding is the vector for the docstring.
	SummaryContextIDs     []string              // SummaryContextIDs records the context IDs used.
	DocstringAccuracy     DocstringAccuracy     // DocstringAccuracy records the docstring accuracy evaluation.
	DocstringCompleteness DocstringCompleteness // DocstringCompleteness records the docstring completeness evaluation.
	ImportantComments     []ImportantComment    // ImportantComments captures structured comment signals.
	ImportantCommentTypes []string              // ImportantCommentTypes lists the indexed comment types.
	Enriched              bool                  // Enriched reports whether enrichment succeeded.
	EnrichedAt            time.Time             // EnrichedAt is when enrichment completed.
	EnrichmentModel       EnrichmentModel       // EnrichmentModel records the provider provenance.
	EnrichmentRunID       string                // EnrichmentRunID ties the update to a run.
}

// DocstringAccuracy records the model's assessment of docstring accuracy.
type DocstringAccuracy string

const (
	// DocstringAccuracyAccurate reports the docstring matches behavior.
	DocstringAccuracyAccurate DocstringAccuracy = "accurate"
	// DocstringAccuracyPartiallyAccurate reports the docstring is partially correct.
	DocstringAccuracyPartiallyAccurate DocstringAccuracy = "partially_accurate"
	// DocstringAccuracyInaccurate reports the docstring is incorrect.
	DocstringAccuracyInaccurate DocstringAccuracy = "inaccurate"
	// DocstringAccuracyNotApplicable reports there is no docstring to assess.
	DocstringAccuracyNotApplicable DocstringAccuracy = "not_applicable"
	// DocstringAccuracyUnknown is used when parsing fails or the model response is invalid.
	DocstringAccuracyUnknown DocstringAccuracy = "unknown"
)

// DocstringCompleteness records the model's assessment of docstring completeness.
type DocstringCompleteness string

const (
	// DocstringCompletenessComplete reports the docstring fully describes behavior.
	DocstringCompletenessComplete DocstringCompleteness = "complete"
	// DocstringCompletenessPartial reports the docstring is incomplete.
	DocstringCompletenessPartial DocstringCompleteness = "partial"
	// DocstringCompletenessMissing reports the docstring omits key behavior.
	DocstringCompletenessMissing DocstringCompleteness = "missing"
	// DocstringCompletenessNotApplicable reports there is no docstring to assess.
	DocstringCompletenessNotApplicable DocstringCompleteness = "not_applicable"
	// DocstringCompletenessUnknown is used when parsing fails or the model response is invalid.
	DocstringCompletenessUnknown DocstringCompleteness = "unknown"
)

// ImportantCommentType labels a comment signal for indexing.
type ImportantCommentType string

const (
	// ImportantCommentTodo marks TODO-style notes.
	ImportantCommentTodo ImportantCommentType = "todo"
	// ImportantCommentFixme marks FIXME-style notes.
	ImportantCommentFixme ImportantCommentType = "fixme"
	// ImportantCommentDeprecated marks deprecation notes.
	ImportantCommentDeprecated ImportantCommentType = "deprecated"
	// ImportantCommentWarning marks warning notes.
	ImportantCommentWarning ImportantCommentType = "warning"
	// ImportantCommentNote marks neutral notes worth surfacing.
	ImportantCommentNote ImportantCommentType = "note"
	// ImportantCommentOther captures uncategorized comment signals.
	ImportantCommentOther ImportantCommentType = "other"
)

// ImportantComment captures a structured comment signal extracted by the LLM.
type ImportantComment struct {
	Type   ImportantCommentType `json:"type"`
	Text   string               `json:"text"`
	Line   int                  `json:"line,omitempty"`
	Column int                  `json:"col,omitempty"`
}
