// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"path/filepath"
	"strings"
	"time"

	"github.com/charmbracelet/huh"
)

// resolveRequestedRef selects the ref string from explicit inputs.
func resolveRequestedRef(ref string, version string) string {
	ref = strings.TrimSpace(ref)
	if ref != "" {
		return ref
	}
	return strings.TrimSpace(version)
}

// resolveCheckoutTargetRef selects the revision that must control the checked-out tree.
func resolveCheckoutTargetRef(requestedRef string, explicitBranch string, explicitCommit string, persistedRef string) string {
	if commit := strings.TrimSpace(explicitCommit); commit != "" {
		return commit
	}
	if ref := strings.TrimSpace(requestedRef); ref != "" {
		return ref
	}
	if branch := strings.TrimSpace(explicitBranch); branch != "" && !strings.EqualFold(branch, "HEAD") {
		return branch
	}
	return strings.TrimSpace(persistedRef)
}

// defaultArtifactRef picks a ref when interactive selection is disabled.
func defaultArtifactRef(latestRelease string, latestTag string) string {
	latestRelease = strings.TrimSpace(latestRelease)
	if latestRelease != "" {
		return latestRelease
	}
	latestTag = strings.TrimSpace(latestTag)
	if latestTag != "" {
		return latestTag
	}
	return "HEAD"
}

// supportsVersionSelection reports whether version tags/releases are available.
func supportsVersionSelection(latestRelease string, latestTag string) bool {
	return strings.TrimSpace(latestRelease) != "" || strings.TrimSpace(latestTag) != ""
}

// promptArtifactRefSelection prompts for a repo ref choice.
func promptArtifactRefSelection(latestRelease string, latestTag string) (string, error) {
	latestRelease = strings.TrimSpace(latestRelease)
	latestTag = strings.TrimSpace(latestTag)
	options := make([]huh.Option[string], 0, 4)
	if latestRelease != "" {
		options = append(options, huh.NewOption(fmt.Sprintf("Latest release (%s)", latestRelease), latestRelease))
	}
	if latestTag != "" && latestTag != latestRelease {
		options = append(options, huh.NewOption(fmt.Sprintf("Latest tag (%s)", latestTag), latestTag))
	}
	options = append(options, huh.NewOption("HEAD (default branch)", "HEAD"))
	options = append(options, huh.NewOption("Custom ref...", "custom"))

	var choice string
	if err := huh.NewSelect[string]().
		Title("Select the repo version to ingest").
		Options(options...).
		Value(&choice).
		Run(); err != nil {
		return "", err
	}
	if choice != "custom" {
		return choice, nil
	}
	var ref string
	if err := huh.NewInput().
		Title("Enter a git ref (tag/branch/commit)").
		Value(&ref).
		Run(); err != nil {
		return "", err
	}
	ref = strings.TrimSpace(ref)
	if ref == "" {
		return "", fmt.Errorf("ref is required")
	}
	return ref, nil
}

// promptCommitSelection prompts for a commit hash when version tags are unavailable.
func promptCommitSelection() (string, error) {
	var ref string
	if err := huh.NewInput().
		Title("Enter a git commit hash").
		Description("This repo does not publish semver tags. Use a commit hash.").
		Validate(validateCommitHash).
		Value(&ref).
		Run(); err != nil {
		return "", err
	}
	ref = strings.TrimSpace(ref)
	if ref == "" {
		return "", fmt.Errorf("commit hash is required")
	}
	return ref, nil
}

// validateCommitHash validates that the input looks like a git commit hash.
func validateCommitHash(value string) error {
	value = strings.TrimSpace(value)
	if value == "" {
		return fmt.Errorf("commit hash is required")
	}
	if !isLikelyGitHash(value) {
		return fmt.Errorf("commit hash must be 7-40 hex characters")
	}
	return nil
}

// isLikelyGitHash reports whether the value looks like a git commit hash.
func isLikelyGitHash(value string) bool {
	value = strings.TrimSpace(value)
	if len(value) < 7 || len(value) > 40 {
		return false
	}
	for _, r := range value {
		switch {
		case r >= '0' && r <= '9':
		case r >= 'a' && r <= 'f':
		case r >= 'A' && r <= 'F':
		default:
			return false
		}
	}
	return true
}

// promptUseLatestRelease asks whether to prefer the latest GitHub release.
func promptUseLatestRelease(latestRelease string, requestedRef string) (bool, error) {
	latestRelease = strings.TrimSpace(latestRelease)
	requestedRef = strings.TrimSpace(requestedRef)
	var useLatest bool
	err := huh.NewConfirm().
		Title(fmt.Sprintf("Latest GitHub release is %s. Use it instead of %s?", latestRelease, requestedRef)).
		Affirmative("Use latest release").
		Negative("Keep requested ref").
		Value(&useLatest).
		Run()
	if err != nil {
		return false, err
	}
	return useLatest, nil
}

// updateTempArtifactState persists temp artifact metadata for a run.
func updateTempArtifactState(tempDir string, state tempRepoState, repoID string, ref string, commit string) error {
	tempDir = strings.TrimSpace(tempDir)
	if tempDir == "" {
		return nil
	}
	if strings.TrimSpace(repoID) != "" {
		state.ArtifactID = strings.TrimSpace(repoID)
	}
	if strings.TrimSpace(ref) != "" {
		state.Ref = strings.TrimSpace(ref)
	}
	if strings.TrimSpace(commit) != "" {
		state.Commit = strings.TrimSpace(commit)
	}
	state.UpdatedAt = time.Now().UTC()
	statePath := filepath.Join(tempDir, "state.json")
	return writeTempRepoState(statePath, state)
}
