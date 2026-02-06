// Package tui provides the Bubble Tea-driven interactive UI.
package tui

import (
	"embed"
	"fmt"
)

//go:embed assets/getting_started.md
var embeddedAssets embed.FS

// loadGettingStartedMarkdown returns the embedded getting started content.
func loadGettingStartedMarkdown() (string, error) {
	raw, err := embeddedAssets.ReadFile("assets/getting_started.md")
	if err != nil {
		return "", fmt.Errorf("read embedded getting started: %w", err)
	}
	return string(raw), nil
}
