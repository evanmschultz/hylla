package scope

import (
	"fmt"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// ParseArtifactRef converts an artifact_ref string into a structured
// core.ArtifactRef. The input is trimmed of surrounding whitespace and split
// on the first "@" into ArtifactID and Branch parts; both halves are
// independently trimmed. An empty input (or whitespace-only input) returns an
// "artifact_ref is empty" error; a "@branch" form (or any input whose
// pre-"@" half is empty after trimming) returns an "artifact_ref artifact_id
// is empty" error. Behavior is byte-for-byte identical to the lowercase
// parseArtifactRef helper in internal/cli/mcp_queries.go that this function
// extracts.
func ParseArtifactRef(value string) (core.ArtifactRef, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return core.ArtifactRef{}, fmt.Errorf("artifact_ref is empty")
	}
	parts := strings.SplitN(value, "@", 2)
	ref := core.ArtifactRef{ArtifactID: strings.TrimSpace(parts[0])}
	if ref.ArtifactID == "" {
		return core.ArtifactRef{}, fmt.Errorf("artifact_ref artifact_id is empty")
	}
	if len(parts) == 2 {
		ref.Branch = strings.TrimSpace(parts[1])
	}
	return ref, nil
}

// ParseOptionalRepoRef parses an artifact_ref string when one is provided.
// Empty (or whitespace-only) input returns the zero core.ArtifactRef without
// error; non-empty input is delegated to ParseArtifactRef and inherits its
// behavior (including the "artifact_ref artifact_id is empty" error for the
// "@branch" form). Behavior is byte-for-byte identical to the lowercase
// parseOptionalRepoRef helper in internal/cli/mcp_tools.go that this function
// extracts.
func ParseOptionalRepoRef(value string) (core.ArtifactRef, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return core.ArtifactRef{}, nil
	}
	return ParseArtifactRef(value)
}

// ParseScopedRepoRef parses an artifact_ref string and applies an explicit
// branch override when provided. The repoRefValue is parsed via
// ParseOptionalRepoRef; the branchValue is then trimmed of surrounding
// whitespace and, if non-empty, must accompany a non-empty ArtifactID (else
// the function returns a "branch requires artifact_ref" error). When both
// halves are valid the trimmed branchValue replaces any branch already
// embedded in repoRefValue. Behavior is byte-for-byte identical to the
// lowercase parseScopedRepoRef helper in internal/cli/mcp_tools.go that this
// function extracts.
func ParseScopedRepoRef(repoRefValue string, branchValue string) (core.ArtifactRef, error) {
	repoRef, err := ParseOptionalRepoRef(repoRefValue)
	if err != nil {
		return core.ArtifactRef{}, err
	}
	branch := strings.TrimSpace(branchValue)
	if branch == "" {
		return repoRef, nil
	}
	if repoRef.ArtifactID == "" {
		return core.ArtifactRef{}, fmt.Errorf("branch requires artifact_ref")
	}
	repoRef.Branch = branch
	return repoRef, nil
}
