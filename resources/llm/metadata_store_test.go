// Package llm provides tests for runtime metadata refresh behavior.
package llm

import (
	"context"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"reflect"
	"testing"
	"time"
)

// TestMetadataStore_FetchRemoteSnapshot_NotModifiedPreservesCurrent verifies 304 responses retain the current embedded or cached snapshot data.
func TestMetadataStore_FetchRemoteSnapshot_NotModifiedPreservesCurrent(t *testing.T) {
	t.Parallel()

	store := NewMetadataStore(MetadataStoreOptions{})
	current := store.Snapshot()
	if len(current.Structured.Models) == 0 {
		t.Fatalf("expected embedded structured metadata in the current snapshot")
	}
	if len(current.Pricing.Entries) == 0 {
		t.Fatalf("expected embedded pricing metadata in the current snapshot")
	}

	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/structured_models.json":
			if got := r.Header.Get("If-None-Match"); got != `"structured-etag"` {
				t.Fatalf("structured If-None-Match = %q, want %q", got, `"structured-etag"`)
			}
			w.Header().Set("ETag", `"structured-etag"`)
			w.WriteHeader(http.StatusNotModified)
		case "/model_pricing.json":
			if got := r.Header.Get("If-None-Match"); got != `"pricing-etag"` {
				t.Fatalf("pricing If-None-Match = %q, want %q", got, `"pricing-etag"`)
			}
			w.Header().Set("ETag", `"pricing-etag"`)
			w.WriteHeader(http.StatusNotModified)
		default:
			http.NotFound(w, r)
		}
	}))
	t.Cleanup(server.Close)

	snapshot, state, err := store.fetchRemoteSnapshot(context.Background(), MetadataStoreOptions{
		Enabled:       true,
		StructuredURL: server.URL + "/structured_models.json",
		PricingURL:    server.URL + "/model_pricing.json",
		FetchTimeout:  time.Second,
	}, current, metadataCacheState{
		StructuredETag: `"structured-etag"`,
		PricingETag:    `"pricing-etag"`,
	})
	if err != nil {
		t.Fatalf("fetchRemoteSnapshot: %v", err)
	}
	if !reflect.DeepEqual(snapshot.Structured, current.Structured) {
		t.Fatalf("expected structured metadata to be preserved on 304")
	}
	if !reflect.DeepEqual(snapshot.Pricing, current.Pricing) {
		t.Fatalf("expected pricing metadata to be preserved on 304")
	}
	if state.StructuredETag != `"structured-etag"` {
		t.Fatalf("structured etag = %q, want %q", state.StructuredETag, `"structured-etag"`)
	}
	if state.PricingETag != `"pricing-etag"` {
		t.Fatalf("pricing etag = %q, want %q", state.PricingETag, `"pricing-etag"`)
	}
}

// TestMetadataStore_StartAutoRefresh_UpdatesTTLOnRestart verifies the background refresh loop tracks the latest configured TTL and can still be stopped cleanly.
func TestMetadataStore_StartAutoRefresh_UpdatesTTLOnRestart(t *testing.T) {
	store := NewMetadataStore(MetadataStoreOptions{})
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	t.Cleanup(store.Close)

	if err := store.ApplyOptions(MetadataStoreOptions{
		Enabled:           true,
		BackgroundRefresh: true,
		RefreshTTL:        time.Hour,
	}); err != nil {
		t.Fatalf("ApplyOptions first: %v", err)
	}
	store.StartAutoRefresh(ctx)
	firstStop := store.stop
	firstTTL := store.ttl
	if firstStop == nil {
		t.Fatalf("expected first background refresh loop to start")
	}
	if firstTTL != time.Hour {
		t.Fatalf("first ttl = %s, want %s", firstTTL, time.Hour)
	}

	if err := store.ApplyOptions(MetadataStoreOptions{
		Enabled:           true,
		BackgroundRefresh: true,
		RefreshTTL:        2 * time.Hour,
	}); err != nil {
		t.Fatalf("ApplyOptions second: %v", err)
	}
	store.StartAutoRefresh(ctx)
	secondStop := store.stop
	secondTTL := store.ttl
	if secondStop == nil {
		t.Fatalf("expected replacement background refresh loop to start")
	}
	if secondTTL != 2*time.Hour {
		t.Fatalf("second ttl = %s, want %s", secondTTL, 2*time.Hour)
	}
	if secondStop == nil {
		t.Fatalf("expected updated background refresh loop to remain active")
	}

	store.Close()
	if store.stop != nil {
		t.Fatalf("expected background refresh loop to stop on close")
	}
	if store.ttl != 0 {
		t.Fatalf("expected ttl to reset on close, got %s", store.ttl)
	}
}

// TestMetadataStore_NeedsRefresh_HonorsTTLForEmbeddedAndCacheSnapshots verifies non-remote snapshots still respect the configured TTL instead of refreshing on every access.
func TestMetadataStore_NeedsRefresh_HonorsTTLForEmbeddedAndCacheSnapshots(t *testing.T) {
	t.Parallel()

	store := NewMetadataStore(MetadataStoreOptions{})
	freshState := metadataCacheState{
		LoadedAt:   time.Now().UTC(),
		SourceKind: "embedded",
	}
	if store.needsRefresh(MetadataStoreOptions{Enabled: true, RefreshTTL: 12 * time.Hour}, freshState) {
		t.Fatalf("expected fresh embedded snapshot to honor refresh TTL")
	}
	freshState.SourceKind = "cache"
	if store.needsRefresh(MetadataStoreOptions{Enabled: true, RefreshTTL: 12 * time.Hour}, freshState) {
		t.Fatalf("expected fresh cached snapshot to honor refresh TTL")
	}
	staleState := metadataCacheState{
		LoadedAt:   time.Now().Add(-13 * time.Hour).UTC(),
		SourceKind: "cache",
	}
	if !store.needsRefresh(MetadataStoreOptions{Enabled: true, RefreshTTL: 12 * time.Hour}, staleState) {
		t.Fatalf("expected stale cached snapshot to refresh after TTL")
	}
}

// TestMetadataStore_Reload_PrefersCurrentEmbeddedOverCachedEmbedded verifies restarts replace stale cached embedded metadata with the current embedded catalog.
func TestMetadataStore_Reload_PrefersCurrentEmbeddedOverCachedEmbedded(t *testing.T) {
	t.Parallel()

	cacheDir := t.TempDir()
	store := NewMetadataStore(MetadataStoreOptions{})
	if err := store.ApplyOptions(MetadataStoreOptions{
		Enabled:  false,
		CacheDir: cacheDir,
	}); err != nil {
		t.Fatalf("ApplyOptions: %v", err)
	}

	staleStructured := StructuredModelAllowlist{
		Models: []StructuredModel{
			{
				ProviderType:  "openai",
				ModelID:       "stale-embedded-model",
				Mode:          "json_schema",
				ContextWindow: 1024,
			},
		},
	}
	stalePricing := ModelPricingCatalog{
		SchemaVersion: 1,
		Currency:      "USD",
		Entries: []ModelPricingEntry{
			{
				ProviderType: "openai",
				Operation:    string(PricingOperationCompletion),
				ModelID:      "stale-embedded-model",
				PricingMode:  PricingModeStatic,
				RatesPerMillion: &ModelPricingRatesPerMillion{
					Input:  1,
					Output: 1,
				},
			},
		},
	}
	staleLoadedAt := time.Now().Add(-24 * time.Hour).UTC()
	if err := writeJSONFile(filepath.Join(cacheDir, metadataStateFileName), metadataCacheState{
		SchemaVersion: 1,
		LoadedAt:      staleLoadedAt,
		SourceKind:    "embedded",
	}); err != nil {
		t.Fatalf("write metadata cache state: %v", err)
	}
	if err := writeJSONFile(filepath.Join(cacheDir, metadataStructuredFileName), staleStructured); err != nil {
		t.Fatalf("write stale structured cache: %v", err)
	}
	if err := writeJSONFile(filepath.Join(cacheDir, metadataPricingFileName), stalePricing); err != nil {
		t.Fatalf("write stale pricing cache: %v", err)
	}

	snapshot, state, err := store.reload(context.Background(), store.options())
	if err != nil {
		t.Fatalf("reload: %v", err)
	}
	if state.SourceKind != "embedded" {
		t.Fatalf("state source_kind = %q, want embedded", state.SourceKind)
	}
	if _, ok := MatchStructuredModel("openai", "stale-embedded-model", snapshot.Structured); ok {
		t.Fatalf("expected reload to replace stale cached embedded structured metadata")
	}
	if _, ok := MatchModelPricing("openai", string(PricingOperationCompletion), "stale-embedded-model", snapshot.Pricing); ok {
		t.Fatalf("expected reload to replace stale cached embedded pricing metadata")
	}

	cachedStructured, err := readCachedStructuredModelAllowlist(cacheDir)
	if err != nil {
		t.Fatalf("readCachedStructuredModelAllowlist: %v", err)
	}
	if len(cachedStructured.Models) == 0 {
		t.Fatalf("expected rewritten structured cache to contain embedded models")
	}
	if _, ok := MatchStructuredModel("openai", "stale-embedded-model", cachedStructured); ok {
		t.Fatalf("expected rewritten structured cache to discard stale embedded model")
	}
	cachedPricing, err := readCachedModelPricingCatalog(cacheDir)
	if err != nil {
		t.Fatalf("readCachedModelPricingCatalog: %v", err)
	}
	if len(cachedPricing.Entries) == 0 {
		t.Fatalf("expected rewritten pricing cache to contain embedded pricing entries")
	}
	if _, ok := MatchModelPricing("openai", string(PricingOperationCompletion), "stale-embedded-model", cachedPricing); ok {
		t.Fatalf("expected rewritten pricing cache to discard stale embedded model pricing")
	}
}

// TestDecodeStructuredModelAllowlist_UsesSharedValidation verifies runtime metadata loads enforce the same schema validation as the embedded loader.
func TestDecodeStructuredModelAllowlist_UsesSharedValidation(t *testing.T) {
	t.Parallel()

	if _, err := decodeStructuredModelAllowlist([]byte(`{"models":[{"provider_type":"openai","model_id":"gpt-missing-mode","context_window":64000}]}`)); err == nil {
		t.Fatalf("expected runtime allowlist decoding to reject entries missing mode")
	}
}
