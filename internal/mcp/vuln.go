package mcp

import (
	"context"
	"fmt"

	sdkmcp "github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/evanmschultz/hylla/internal/ports"
)

// vulnDriftInput is the typed input for the hylla_vuln_drift tool. It embeds
// the package-level scope struct so artifact_id AND branch are both mandatory
// scope-gate fields, mirroring every other tool input in this package. An
// unscoped call (missing artifact_id or branch) is rejected before the
// DriftChecker is consulted, per SPEC §1.1.16.
type vulnDriftInput struct {
	scope
}

// driftFindingView is the MCP-facing projection of a ports.DriftFinding. It
// carries only the fields an MCP client needs to act on drift — module path,
// ecosystem, the versions on each surface, and the drift kind. Keeping a
// dedicated view type decouples the wire shape from the storage DTO so the two
// can evolve independently.
type driftFindingView struct {
	// Module is the canonical module path or package name (e.g. "github.com/foo/bar").
	Module string `json:"module"`
	// Ecosystem is the package ecosystem (e.g. "go", "npm").
	Ecosystem string `json:"ecosystem"`
	// ManifestVersion is the version on the manifest surface (empty = absent).
	ManifestVersion string `json:"manifest_version,omitempty"`
	// LockVersion is the version on the lock surface (empty = absent).
	LockVersion string `json:"lock_version,omitempty"`
	// Kind classifies the discrepancy: version-mismatch, missing-lock, or orphan-lock.
	Kind string `json:"kind"`
}

// newDriftFindingView projects a ports.DriftFinding into its MCP wire view.
func newDriftFindingView(f ports.DriftFinding) driftFindingView {
	return driftFindingView{
		Module:          f.Module,
		Ecosystem:       f.Ecosystem,
		ManifestVersion: f.ManifestVersion,
		LockVersion:     f.LockVersion,
		Kind:            string(f.Kind),
	}
}

// vulnDriftOutput is the structured output for the hylla_vuln_drift tool. It
// carries the complete set of cross-surface drift findings for the artifact.
// An empty Findings slice (zero findings) means the manifest and lockfile are
// in sync — the caller can distinguish "no drift" from an error because the
// error path returns a non-nil error, never an empty output.
type vulnDriftOutput struct {
	// ArtifactID echoes the requested artifact so the caller can correlate the
	// result to the request without retaining the input.
	ArtifactID string `json:"artifact_id"`
	// Findings are the cross-surface drift findings sorted by (module, kind).
	// Empty slice means no drift was detected.
	Findings []driftFindingView `json:"findings"`
}

// handleVulnDrift serves hylla_vuln_drift. It validates the (artifact_id,
// branch) scope gate via in.validate(), delegates to the DriftChecker port, and
// projects each DriftFinding into its MCP wire view. Both artifact_id and branch
// are mandatory per §1.1.16 — an unscoped or branch-less call is rejected with
// an explicit error so the caller learns exactly why.
func (s *Server) handleVulnDrift(
	ctx context.Context,
	_ *sdkmcp.CallToolRequest,
	in vulnDriftInput,
) (*sdkmcp.CallToolResult, vulnDriftOutput, error) {
	if err := in.validate(); err != nil {
		return nil, vulnDriftOutput{}, fmt.Errorf("mcp: hylla_vuln_drift: %w", err)
	}
	if s.driftChecker == nil {
		return nil, vulnDriftOutput{}, fmt.Errorf("mcp: hylla_vuln_drift: drift checker not configured")
	}

	findings, err := s.driftChecker.DepDrift(ctx, in.ref())
	if err != nil {
		return nil, vulnDriftOutput{}, fmt.Errorf("mcp: hylla_vuln_drift: %w", err)
	}

	views := make([]driftFindingView, 0, len(findings))
	for _, f := range findings {
		views = append(views, newDriftFindingView(f))
	}
	return nil, vulnDriftOutput{ArtifactID: in.ArtifactID, Findings: views}, nil
}
