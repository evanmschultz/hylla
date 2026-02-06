// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"fmt"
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
