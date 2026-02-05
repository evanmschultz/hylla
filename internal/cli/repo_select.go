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

// defaultRepoRef picks a ref when interactive selection is disabled.
func defaultRepoRef(latestRelease string, latestTag string) string {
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

// promptRepoRefSelection prompts for a repo ref choice.
func promptRepoRefSelection(latestRelease string, latestTag string) (string, error) {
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

// updateTempRepoState persists temp repo metadata for a run.
func updateTempRepoState(tempDir string, state tempRepoState, repoID string, ref string, commit string) error {
	tempDir = strings.TrimSpace(tempDir)
	if tempDir == "" {
		return nil
	}
	if strings.TrimSpace(repoID) != "" {
		state.RepoID = strings.TrimSpace(repoID)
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
