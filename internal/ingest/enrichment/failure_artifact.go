// Package enrichment orchestrates LLM summaries and embeddings after structural ingest.
package enrichment

import (
	"encoding/json"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/evanmschultz/hylla/internal/core"
)

const (
	// summaryFailureArtifactDir stores structured summary failure artifacts.
	summaryFailureArtifactDir = ".hylla/logs/llm-failures"
)

// summaryFailureArtifact captures a structured summary failure payload.
type summaryFailureArtifact struct {
	TimestampUTC       string  `json:"timestamp_utc"`
	ArtifactRef        string  `json:"artifact_ref"`
	RunID              string  `json:"run_id"`
	NodeType           string  `json:"node_type"`
	NodeID             string  `json:"node_id"`
	BlockKind          string  `json:"block_kind,omitempty"`
	SummaryProvider    string  `json:"summary_provider"`
	SummaryInterface   string  `json:"summary_interface"`
	SummaryModel       string  `json:"summary_model"`
	SummaryTemperature float64 `json:"summary_temperature"`
	Error              string  `json:"error"`
	Prompt             string  `json:"prompt"`
	RawResponse        string  `json:"raw_response"`
	SummarySchema      string  `json:"summary_schema"`
}

// buildSummaryFailureArtifact assembles a failure artifact for structured summary errors.
func buildSummaryFailureArtifact(req Request, nodeType core.EnrichmentNodeType, nodeID string, blockKind core.BlockKind, prompt string, rawResponse string, err error, schemaText string) *summaryFailureArtifact {
	if nodeType == "" || strings.TrimSpace(nodeID) == "" || err == nil {
		return nil
	}
	artifact := summaryFailureArtifact{
		TimestampUTC:       time.Now().UTC().Format(time.RFC3339Nano),
		ArtifactRef:        req.ArtifactRef.String(),
		RunID:              req.RunID,
		NodeType:           string(nodeType),
		NodeID:             nodeID,
		SummaryProvider:    req.SummaryProvider,
		SummaryInterface:   req.SummaryInterface,
		SummaryModel:       req.SummaryModel,
		SummaryTemperature: req.SummaryTemperature,
		Error:              err.Error(),
		Prompt:             prompt,
		RawResponse:        rawResponse,
		SummarySchema:      schemaText,
	}
	if blockKind != "" {
		artifact.BlockKind = string(blockKind)
	}
	return &artifact
}

// writeSummaryFailureArtifact writes a structured summary failure artifact to disk.
func writeSummaryFailureArtifact(dir string, artifact summaryFailureArtifact) (string, error) {
	targetDir, err := resolveFailureArtifactDir(dir)
	if err != nil {
		return "", err
	}
	if err := os.MkdirAll(targetDir, 0o755); err != nil {
		return "", fmt.Errorf("create failure artifact dir: %w", err)
	}
	filename := failureArtifactFilename(artifact)
	path := filepath.Join(targetDir, filename)
	payload, err := json.MarshalIndent(artifact, "", "  ")
	if err != nil {
		return "", fmt.Errorf("marshal failure artifact: %w", err)
	}
	if err := os.WriteFile(path, payload, 0o600); err != nil {
		return "", fmt.Errorf("write failure artifact: %w", err)
	}
	return path, nil
}

// resolveFailureArtifactDir picks a write location relative to the repo root.
func resolveFailureArtifactDir(dir string) (string, error) {
	if strings.TrimSpace(dir) == "" {
		return "", fmt.Errorf("failure artifact dir is empty")
	}
	if filepath.IsAbs(dir) {
		return dir, nil
	}
	cwd, err := os.Getwd()
	if err != nil {
		return "", fmt.Errorf("get working dir: %w", err)
	}
	root := findRepoRoot(cwd)
	if root == "" {
		root = cwd
	}
	return filepath.Join(root, dir), nil
}

// findRepoRoot walks upward to locate a repo root marker.
func findRepoRoot(start string) string {
	dir := start
	for {
		if isRepoMarker(dir) {
			return dir
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return ""
		}
		dir = parent
	}
}

// isRepoMarker reports whether the directory contains repo root sentinels.
func isRepoMarker(dir string) bool {
	return pathExists(filepath.Join(dir, ".git")) ||
		pathExists(filepath.Join(dir, "go.mod")) ||
		pathExists(filepath.Join(dir, ".hylla"))
}

// pathExists reports whether the path exists on disk.
func pathExists(path string) bool {
	_, err := os.Stat(path)
	return err == nil
}

// failureArtifactFilename builds a deterministic artifact filename.
func failureArtifactFilename(artifact summaryFailureArtifact) string {
	runID := safeFilenameComponent(artifact.RunID, 32)
	nodeType := safeFilenameComponent(artifact.NodeType, 16)
	hash := shortHash(artifact.NodeID)
	timestamp := safeFilenameComponent(artifact.TimestampUTC, 32)
	return fmt.Sprintf("summary_failure_run_%s_%s_%s_%s.json", runID, nodeType, hash, timestamp)
}

// safeFilenameComponent sanitizes a value for filesystem-safe filenames.
func safeFilenameComponent(value string, maxLen int) string {
	text := strings.TrimSpace(value)
	if text == "" {
		return "unknown"
	}
	var builder strings.Builder
	builder.Grow(len(text))
	for _, r := range text {
		if (r >= 'a' && r <= 'z') || (r >= 'A' && r <= 'Z') || (r >= '0' && r <= '9') {
			builder.WriteRune(r)
			continue
		}
		builder.WriteByte('_')
	}
	out := strings.Trim(builder.String(), "_")
	if out == "" {
		return "unknown"
	}
	if maxLen > 0 && len(out) > maxLen {
		out = out[:maxLen]
	}
	return out
}

// shortHash returns a stable hash for filename disambiguation.
func shortHash(value string) string {
	if strings.TrimSpace(value) == "" {
		return "unknown"
	}
	hasher := fnv.New32a()
	_, _ = hasher.Write([]byte(value))
	return fmt.Sprintf("%x", hasher.Sum32())
}
