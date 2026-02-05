// Package cli wires CLI commands to application services.
package cli

import (
	"os"
	"path/filepath"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// resolveIngestTempBase returns the base directory for temporary ingest clones.
func resolveIngestTempBase(config core.Config) string {
	override := strings.TrimSpace(config.Ingest.TempDir)
	if override == "" {
		return defaultIngestTempBase()
	}
	if filepath.IsAbs(override) {
		return filepath.Clean(override)
	}
	if strings.TrimSpace(config.Meta.ConfigPath) != "" {
		return filepath.Clean(filepath.Join(filepath.Dir(config.Meta.ConfigPath), override))
	}
	abs, err := filepath.Abs(override)
	if err != nil {
		return filepath.Clean(override)
	}
	return abs
}

// defaultIngestTempBase returns the default base directory for temp clones.
func defaultIngestTempBase() string {
	cacheDir, err := os.UserCacheDir()
	if err != nil || strings.TrimSpace(cacheDir) == "" {
		cacheDir = os.TempDir()
	}
	return filepath.Join(cacheDir, "hylla")
}
