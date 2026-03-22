// Package cli wires CLI commands to application services.
package cli

import (
	"github.com/evanmschultz/hylla/internal/core"
	updatepkg "github.com/evanmschultz/hylla/internal/update"
)

// updatePolicyResolution captures one stored or inferred lineage policy decision.
type updatePolicyResolution = updatepkg.PolicyResolution

// inferUpdatePolicyForIngest derives the default persisted policy for one explicit ingest request.
func inferUpdatePolicyForIngest(artifactRef core.ArtifactRef, requestedRef string, branch string, commit string, commitExplicit bool, latestRelease string) *core.ArtifactUpdatePolicy {
	return updatepkg.InferUpdatePolicyForIngest(artifactRef, requestedRef, branch, commit, commitExplicit, latestRelease)
}

// resolveStoredOrInferredUpdatePolicy returns the persisted policy or a safe legacy inference outcome.
func resolveStoredOrInferredUpdatePolicy(metadata core.ArtifactMetadata) updatePolicyResolution {
	return updatepkg.ResolveStoredOrInferredPolicy(metadata)
}
