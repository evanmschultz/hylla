package core

// EnrichmentMode names which enrichments an ingest pipeline runs per SPEC §3.1.5.
// Three values are defined (see the constants below); any other value, including
// the zero value EnrichmentMode(""), is invalid. (A3.a — zero value NOT valid)
//
// Boundary discipline. Callers that receive a raw string from an untyped boundary
// (TOML config field, CLI flag value, JSON body, MCP tool param) MUST guarantee
// the input matches one of the three SPEC §3.1.5 values exactly, then IsValid()-
// gate the cast before promoting the typed EnrichmentMode to downstream code.
// The exact-match mechanism is wire-format-specific: TOML parsers already strip
// surrounding whitespace, so a TOML loader can skip trim; JSON / CLI / MCP-param
// boundaries typically need strings.TrimSpace before cast. (A3.b — boundary
// guarantee + wire-format-specific mechanism)
//
// Downstream consumers MUST NOT re-cast the typed EnrichmentMode to string for
// re-trim or re-validation — the value is trusted once it crosses the parse
// boundary. (A3.c — no re-trim downstream)
//
// String() implements fmt.Stringer; IsValid() reports set-membership. No other
// methods are defined; ParseEnrichmentMode, Validate, AllEnrichmentModes, and
// JSON/TOML marshaler hooks are deferred to the first loader drop that needs them.
type EnrichmentMode string

// EnrichmentMode constants — exactly these three values are valid per SPEC §3.1.5.
const (
	// EnrichmentModeStructuralOnly skips all LLM enrichment. Ingest runs only the
	// structural parsing layer; no summaries, no embeddings.
	EnrichmentModeStructuralOnly EnrichmentMode = "structural_only"

	// EnrichmentModeEmbeddingsOnly runs embeddings without summaries.
	EnrichmentModeEmbeddingsOnly EnrichmentMode = "embeddings_only"

	// EnrichmentModeFull runs summaries and embeddings.
	EnrichmentModeFull EnrichmentMode = "full_enrichment"
)

// String returns the underlying string value. EnrichmentMode("foo").String() == "foo".
// Implements fmt.Stringer for ergonomic logging / error messages.
func (m EnrichmentMode) String() string { return string(m) }

// IsValid reports whether m is one of the three SPEC §3.1.5 modes. The zero value
// EnrichmentMode("") is NOT valid; callers consuming raw strings (config / CLI /
// MCP params) MUST check IsValid before passing to downstream code.
func (m EnrichmentMode) IsValid() bool {
	switch m {
	case EnrichmentModeStructuralOnly, EnrichmentModeEmbeddingsOnly, EnrichmentModeFull:
		return true
	}
	return false
}
