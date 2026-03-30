// Package cli wires CLI commands to application services.
package cli

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
	"github.com/evanmschultz/hylla/resources/llm"
)

const (
	// defaultMetadataSourceBaseURL points at the canonical Hylla metadata files in the upstream repository.
	defaultMetadataSourceBaseURL = "https://raw.githubusercontent.com/evanmschultz/hylla/main/resources/llm"
)

// configureLLMMetadataStore applies runtime metadata settings to the shared store.
func configureLLMMetadataStore(ctx context.Context, config core.Config, startBackground bool) (*llm.MetadataStore, error) {
	if ctx == nil {
		ctx = context.Background()
	}
	store := llm.DefaultMetadataStore()
	if store == nil {
		store = llm.NewMetadataStore(llm.MetadataStoreOptions{})
		llm.SetDefaultMetadataStore(store)
	}

	cacheDir, err := resolveMetadataCacheDir(config.Metadata.CacheDir)
	if err != nil {
		return nil, err
	}
	opts := llm.MetadataStoreOptions{
		Enabled:           metadataEnabled(config.Metadata.Enabled),
		SourceBaseURL:     metadataSourceBaseURL(config.Metadata.SourceBaseURL),
		StructuredURL:     strings.TrimSpace(config.Metadata.StructuredURL),
		PricingURL:        strings.TrimSpace(config.Metadata.PricingURL),
		CacheDir:          cacheDir,
		RefreshTTL:        config.Metadata.RefreshTTL,
		FetchTimeout:      config.Metadata.FetchTimeout,
		BackgroundRefresh: metadataBackgroundEnabled(config.Metadata.BackgroundRefresh) && startBackground,
	}
	if err := store.ApplyOptions(opts); err != nil {
		return nil, err
	}
	if startBackground && opts.Enabled && opts.BackgroundRefresh {
		store.StartAutoRefresh(ctx)
	}
	if opts.Enabled {
		_ = store.Refresh(ctx)
	}
	return store, nil
}

// metadataEnabled reports whether runtime metadata refresh is enabled.
func metadataEnabled(value *bool) bool {
	if value == nil {
		return true
	}
	return *value
}

// metadataBackgroundEnabled reports whether background refresh is enabled.
func metadataBackgroundEnabled(value *bool) bool {
	if value == nil {
		return true
	}
	return *value
}

// metadataSourceBaseURL chooses the remote metadata base URL, falling back to the canonical upstream path.
func metadataSourceBaseURL(value string) string {
	value = strings.TrimSpace(value)
	if value != "" {
		return value
	}
	return defaultMetadataSourceBaseURL
}

// resolveMetadataCacheDir resolves the metadata cache directory override or default path.
func resolveMetadataCacheDir(override string) (string, error) {
	override = strings.TrimSpace(override)
	if override != "" {
		if filepath.IsAbs(override) {
			return filepath.Clean(override), nil
		}
		abs, err := filepath.Abs(override)
		if err != nil {
			return "", fmt.Errorf("resolve metadata cache dir: %w", err)
		}
		return abs, nil
	}
	return resolveHyllaMetadataCacheDir()
}

// shouldBackgroundRefreshMetadata reports whether the current command path is long-lived.
func shouldBackgroundRefreshMetadata(args []string) bool {
	if len(args) == 0 {
		return true
	}
	switch strings.TrimSpace(args[0]) {
	case interactiveCommandName, "mcp":
		return true
	default:
		return false
	}
}

// loadStructuredModelAllowlistFallback returns the current allowlist or an empty fallback on error.
func loadStructuredModelAllowlistFallback(logger ports.Logger) llm.StructuredModelAllowlist {
	allowlist, err := llm.LoadStructuredModelAllowlist()
	if err == nil && len(allowlist.Models) > 0 {
		return allowlist
	}
	allowlist = llm.DefaultMetadataStore().Snapshot().Structured
	if len(allowlist.Models) > 0 {
		if err != nil && logger != nil {
			logger.Warn("structured model allowlist load failed; using current snapshot fallback", "err", err)
		}
		return allowlist
	}
	if logger != nil {
		if err != nil {
			logger.Warn("structured model allowlist load failed and snapshot fallback is empty", "err", err)
		} else {
			logger.Warn("structured model allowlist snapshot is empty")
		}
	}
	return llm.StructuredModelAllowlist{}
}
