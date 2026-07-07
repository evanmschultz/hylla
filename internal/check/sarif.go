// Package check implements the SPEC §6.12 heuristic-check pipeline: given an
// analysis corpus and a set of registered per-language Analyzers, it runs every
// registered check, collects the resulting lang.Findings, validates them
// against the §6.12 falsifiable contract, and serializes them to a minimal
// SARIF 2.1.0-shaped result.
//
// The pipeline is provider-agnostic, deterministic, and uses no LLM. It builds
// directly on the internal/lang Analyzer contract (the registry maps a
// bage.Lang to a concrete Analyzer; the pipeline drives all registered
// analyzers over a single AnalysisInput).
package check

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/lang"
)

// SARIF schema constants. The pipeline emits a minimal but spec-conformant
// SARIF 2.1.0 document: a single run with one tool driver and the collected
// results. Full SARIF (rules metadata, taxonomies, related locations) is a
// fast-follow — this is the in-process canonical serialization shape.
const (
	// sarifVersion is the SARIF specification version this pipeline targets.
	sarifVersion = "2.1.0"
	// sarifSchema is the canonical SARIF 2.1.0 JSON schema URI as published by
	// SchemaStore (https://www.schemastore.org/). GitHub code scanning and
	// other SARIF consumers validate against this URI.
	sarifSchema = "https://json.schemastore.org/sarif-2.1.0.json"
	// toolDriverName identifies Hylla as the producing tool in SARIF output.
	toolDriverName = "hylla"
)

// SARIFLog is the root of a SARIF 2.1.0 document. It carries the schema URI,
// the version discriminant, and the set of analysis runs. The pipeline always
// emits exactly one Run per Serialize call.
type SARIFLog struct {
	Schema  string     `json:"$schema"`
	Version string     `json:"version"`
	Runs    []SARIFRun `json:"runs"`
}

// SARIFRun is one analysis run: the tool that produced the results plus the
// results themselves.
type SARIFRun struct {
	Tool    SARIFTool     `json:"tool"`
	Results []SARIFResult `json:"results"`
}

// SARIFTool identifies the analysis tool via its driver component.
type SARIFTool struct {
	Driver SARIFDriver `json:"driver"`
}

// SARIFDriver names the tool component that produced the results.
type SARIFDriver struct {
	Name string `json:"name"`
}

// SARIFResult is one finding in SARIF form: the rule that produced it, the
// human-readable message, and the physical locations it applies to.
type SARIFResult struct {
	RuleID    string          `json:"ruleId"`
	Message   SARIFMessage    `json:"message"`
	Locations []SARIFLocation `json:"locations,omitempty"`
}

// SARIFMessage carries the human-readable text of a result.
type SARIFMessage struct {
	Text string `json:"text"`
}

// SARIFLocation wraps a physical location for a result.
type SARIFLocation struct {
	PhysicalLocation SARIFPhysicalLocation `json:"physicalLocation"`
}

// SARIFPhysicalLocation pins a result to an artifact (file) and an optional
// region (line range) within it. Region is a pointer so that file-level
// findings (StartLine == 0) can omit the field entirely — SARIF 2.1.0 §3.28.4
// requires startLine >= 1 when the region object is present.
type SARIFPhysicalLocation struct {
	ArtifactLocation SARIFArtifactLocation `json:"artifactLocation"`
	Region           *SARIFRegion          `json:"region,omitempty"`
}

// SARIFArtifactLocation identifies the source file by URI.
type SARIFArtifactLocation struct {
	URI string `json:"uri"`
}

// SARIFRegion identifies the line range of a result within its artifact.
// StartLine is 1-indexed per the SARIF 2.1.0 region contract.
type SARIFRegion struct {
	StartLine int `json:"startLine"`
}

// filePathToURI converts an absolute OS file path to a file:// URI as required
// by SARIF 2.1.0 §3.4.2 (artifactLocation.uri must be a URI, not a raw path).
// Paths that already carry a file:// prefix are returned unchanged.
//
// On all supported platforms the path is expected to be absolute (starting with
// '/'); the resulting URI is "file://" + path. Windows drive-letter paths are
// not handled here (Hylla runs on Linux/macOS).
func filePathToURI(path string) string {
	if strings.HasPrefix(path, "file://") {
		return path
	}
	return fmt.Sprintf("file://%s", path)
}

// findingToResult maps a single lang.Finding to its SARIF result form. A
// Finding with a zero-value Location (file/package-granularity findings) emits
// no Locations entry; a Finding with a FilePath emits one physicalLocation.
//
// The §6.12 SourceLocation Godoc maps FilePath → artifactLocation.uri (as a
// file:// URI per SARIF §3.4.2) and the line region → region.startLine
// (1-indexed per SARIF §3.28.4). The region is OMITTED when StartLine == 0
// (file-level findings have no precise line number); emitting startLine: 0
// would be spec-invalid.
func findingToResult(f lang.Finding) SARIFResult {
	res := SARIFResult{
		RuleID:  f.Rule,
		Message: SARIFMessage{Text: f.Message},
	}
	if f.Location.FilePath != "" {
		pl := SARIFPhysicalLocation{
			ArtifactLocation: SARIFArtifactLocation{URI: filePathToURI(f.Location.FilePath)},
		}
		// Only emit a region when we have a valid (>= 1) start line; a zero
		// startLine is SARIF-invalid (§3.28.4) and must be omitted entirely.
		if f.Location.StartLine > 0 {
			pl.Region = &SARIFRegion{StartLine: f.Location.StartLine}
		}
		res.Locations = []SARIFLocation{{PhysicalLocation: pl}}
	}
	return res
}
