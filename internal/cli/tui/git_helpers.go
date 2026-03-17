// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
	"strconv"
	"strings"
)

// isLikelyGitHash reports whether a value looks like a git commit hash.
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

// validateCommitHash validates a commit hash input for Huh.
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

// isLikelySemverVersionTag reports whether a value looks like vMAJOR.MINOR.PATCH or module/vMAJOR.MINOR.PATCH.
func isLikelySemverVersionTag(value string) bool {
	value, ok := semverTagCore(value)
	if !ok {
		return false
	}
	core := strings.TrimPrefix(value, "v")
	core = strings.SplitN(core, "+", 2)[0]
	if idx := strings.Index(core, "-"); idx >= 0 {
		core = core[:idx]
	}
	parts := strings.Split(core, ".")
	if len(parts) != 3 {
		return false
	}
	for _, part := range parts {
		if part == "" {
			return false
		}
		if _, err := strconv.Atoi(part); err != nil {
			return false
		}
	}
	return true
}

// semverTagCore extracts the semver segment from a tag, allowing optional module prefixes.
func semverTagCore(value string) (string, bool) {
	value = strings.TrimSpace(value)
	if value == "" {
		return "", false
	}
	if idx := strings.LastIndex(value, "/"); idx >= 0 {
		prefix := strings.TrimSpace(value[:idx])
		if !isValidVersionTagPrefix(prefix) {
			return "", false
		}
		value = strings.TrimSpace(value[idx+1:])
	}
	if !strings.HasPrefix(value, "v") {
		return "", false
	}
	return value, true
}

// isValidVersionTagPrefix reports whether a module prefix contains non-empty path segments.
func isValidVersionTagPrefix(prefix string) bool {
	prefix = strings.TrimSpace(prefix)
	if prefix == "" || strings.HasPrefix(prefix, "/") || strings.HasSuffix(prefix, "/") {
		return false
	}
	for _, segment := range strings.Split(prefix, "/") {
		if strings.TrimSpace(segment) == "" {
			return false
		}
	}
	return true
}

// validateSemverVersionTag validates a version tag input for Huh.
func validateSemverVersionTag(value string) error {
	value = strings.TrimSpace(value)
	if value == "" {
		return fmt.Errorf("version tag is required")
	}
	if !isLikelySemverVersionTag(value) {
		return fmt.Errorf("version tag must look like v1.2.3 or module/v1.2.3")
	}
	return nil
}

// normalizeGitHubRepoInput canonicalizes GitHub source input into a clone URL.
func normalizeGitHubRepoInput(value string) (string, error) {
	value = strings.TrimSpace(value)
	if value == "" {
		return "", fmt.Errorf("GitHub source URL is required")
	}
	switch {
	case strings.HasPrefix(value, "git@github.com:"):
		path := strings.TrimPrefix(value, "git@github.com:")
		return normalizeGitHubRepoPath(path)
	case strings.HasPrefix(value, "https://github.com/"):
		path := strings.TrimPrefix(value, "https://github.com/")
		return normalizeGitHubRepoPath(path)
	case strings.HasPrefix(value, "http://github.com/"):
		path := strings.TrimPrefix(value, "http://github.com/")
		return normalizeGitHubRepoPath(path)
	case strings.HasPrefix(value, "github.com/"):
		path := strings.TrimPrefix(value, "github.com/")
		return normalizeGitHubRepoPath(path)
	case strings.Contains(value, "://"):
		return "", fmt.Errorf("only GitHub source URLs are supported")
	default:
		return normalizeGitHubRepoPath(value)
	}
}

// normalizeGitHubRepoPath canonicalizes owner/repo source paths into clone URL form.
func normalizeGitHubRepoPath(path string) (string, error) {
	path = strings.TrimSpace(path)
	path = strings.TrimPrefix(path, "/")
	path = strings.TrimSuffix(path, "/")
	path = strings.TrimSuffix(path, ".git")
	parts := strings.Split(path, "/")
	if len(parts) != 2 {
		return "", fmt.Errorf("GitHub source must look like owner/repo")
	}
	owner := strings.TrimSpace(parts[0])
	repo := strings.TrimSpace(parts[1])
	if owner == "" || repo == "" {
		return "", fmt.Errorf("GitHub source must look like owner/repo")
	}
	return fmt.Sprintf("https://github.com/%s/%s.git", owner, repo), nil
}
