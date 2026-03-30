// Package llm provides embedded metadata for LLM capabilities.
package llm

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

const (
	defaultMetadataSourceBaseURL = "https://raw.githubusercontent.com/evanmschultz/hylla/main/resources/llm"
	defaultMetadataRefreshTTL    = 12 * time.Hour
	defaultMetadataFetchTimeout  = 30 * time.Second
	metadataStructuredFileName   = "structured_models.json"
	metadataPricingFileName      = "model_pricing.json"
	metadataStateFileName        = "metadata_state.json"
)

// MetadataStoreOptions configures runtime metadata refresh behavior.
type MetadataStoreOptions struct {
	// Enabled toggles remote refresh behavior.
	Enabled bool
	// SourceBaseURL names the remote directory containing metadata JSON files.
	SourceBaseURL string
	// StructuredURL optionally overrides the structured-model metadata URL.
	StructuredURL string
	// PricingURL optionally overrides the pricing metadata URL.
	PricingURL string
	// CacheDir stores refreshed JSON and state on disk when provided.
	CacheDir string
	// RefreshTTL controls how often stale metadata is refreshed.
	RefreshTTL time.Duration
	// FetchTimeout bounds one remote fetch request.
	FetchTimeout time.Duration
	// BackgroundRefresh enables a ticker loop for long-lived processes.
	BackgroundRefresh bool
}

// MetadataSnapshot captures the current structured-model and pricing catalog state.
type MetadataSnapshot struct {
	// Structured contains the active structured-model allowlist.
	Structured StructuredModelAllowlist
	// Pricing contains the active pricing catalog.
	Pricing ModelPricingCatalog
	// LoadedAt records when the snapshot was last refreshed or loaded from cache.
	LoadedAt time.Time
	// SourceKind reports whether the snapshot came from embedded, cache, or remote data.
	SourceKind string
}

// MetadataStore manages one refreshable metadata snapshot for structured models and pricing.
type MetadataStore struct {
	mu      sync.RWMutex
	opts    MetadataStoreOptions
	state   metadataCacheState
	snap    MetadataSnapshot
	refresh sync.Mutex
	stop    context.CancelFunc
	ttl     time.Duration
}

// metadataCacheState records cache metadata for one runtime snapshot.
type metadataCacheState struct {
	SchemaVersion  int       `json:"schema_version"`
	LoadedAt       time.Time `json:"loaded_at"`
	SourceKind     string    `json:"source_kind"`
	StructuredETag string    `json:"structured_etag,omitempty"`
	PricingETag    string    `json:"pricing_etag,omitempty"`
	StructuredURL  string    `json:"structured_url,omitempty"`
	PricingURL     string    `json:"pricing_url,omitempty"`
}

var (
	defaultMetadataStoreMu sync.RWMutex
	defaultMetadataStore   = newMetadataStore(MetadataStoreOptions{})
)

// NewMetadataStore constructs a refreshable metadata store seeded from embedded metadata.
func NewMetadataStore(opts MetadataStoreOptions) *MetadataStore {
	store := newMetadataStore(opts)
	if err := store.loadEmbeddedSnapshot(); err != nil {
		return store
	}
	return store
}

// DefaultMetadataStore returns the package-wide metadata store used by helper loaders.
func DefaultMetadataStore() *MetadataStore {
	defaultMetadataStoreMu.RLock()
	defer defaultMetadataStoreMu.RUnlock()
	return defaultMetadataStore
}

// SetDefaultMetadataStore replaces the package-wide metadata store.
func SetDefaultMetadataStore(store *MetadataStore) {
	if store == nil {
		return
	}
	defaultMetadataStoreMu.Lock()
	defer defaultMetadataStoreMu.Unlock()
	defaultMetadataStore = store
}

// ApplyOptions updates the store options in place.
func (s *MetadataStore) ApplyOptions(opts MetadataStoreOptions) error {
	if s == nil {
		return fmt.Errorf("metadata store is nil")
	}
	if opts.RefreshTTL <= 0 {
		opts.RefreshTTL = defaultMetadataRefreshTTL
	}
	if opts.FetchTimeout <= 0 {
		opts.FetchTimeout = defaultMetadataFetchTimeout
	}
	if strings.TrimSpace(opts.SourceBaseURL) == "" {
		opts.SourceBaseURL = defaultMetadataSourceBaseURL
	}
	if strings.TrimSpace(opts.CacheDir) != "" {
		cacheDir := filepath.Clean(strings.TrimSpace(opts.CacheDir))
		if err := os.MkdirAll(cacheDir, 0o700); err != nil {
			return fmt.Errorf("ensure metadata cache dir: %w", err)
		}
		opts.CacheDir = cacheDir
	}

	s.mu.Lock()
	s.opts = opts
	s.mu.Unlock()
	return nil
}

// Snapshot returns a copy of the current metadata snapshot.
func (s *MetadataStore) Snapshot() MetadataSnapshot {
	if s == nil {
		return MetadataSnapshot{}
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.snap
}

// LoadStructuredModelAllowlist returns the current structured-model allowlist, refreshing when stale.
func (s *MetadataStore) LoadStructuredModelAllowlist(ctx context.Context) (StructuredModelAllowlist, error) {
	if s == nil {
		return StructuredModelAllowlist{}, fmt.Errorf("metadata store is nil")
	}
	if err := s.ensureFresh(ctx); err != nil {
		return StructuredModelAllowlist{}, err
	}
	return s.Snapshot().Structured, nil
}

// LoadModelPricingCatalog returns the current pricing catalog, refreshing when stale.
func (s *MetadataStore) LoadModelPricingCatalog(ctx context.Context) (ModelPricingCatalog, error) {
	if s == nil {
		return ModelPricingCatalog{}, fmt.Errorf("metadata store is nil")
	}
	if err := s.ensureFresh(ctx); err != nil {
		return ModelPricingCatalog{}, err
	}
	return s.Snapshot().Pricing, nil
}

// Refresh reloads metadata from cache, remote sources, or embedded fallback data.
func (s *MetadataStore) Refresh(ctx context.Context) error {
	if s == nil {
		return fmt.Errorf("metadata store is nil")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	s.refresh.Lock()
	defer s.refresh.Unlock()

	opts := s.options()
	snapshot, state, err := s.reload(ctx, opts)
	if err != nil && snapshot.SourceKind == "" {
		return err
	}
	s.mu.Lock()
	s.snap = snapshot
	s.state = state
	s.mu.Unlock()
	return nil
}

// StartAutoRefresh begins one background refresh loop for the store.
func (s *MetadataStore) StartAutoRefresh(ctx context.Context) {
	if s == nil {
		return
	}
	opts := s.options()
	if !opts.Enabled || !opts.BackgroundRefresh || opts.RefreshTTL <= 0 {
		s.Close()
		return
	}
	if ctx == nil {
		ctx = context.Background()
	}
	s.mu.Lock()
	if s.stop != nil && s.ttl == opts.RefreshTTL {
		s.mu.Unlock()
		return
	}
	cancel := s.stop
	s.stop = nil
	s.ttl = 0
	s.mu.Unlock()
	if cancel != nil {
		cancel()
	}
	refreshCtx, refreshCancel := context.WithCancel(ctx)
	s.mu.Lock()
	s.stop = refreshCancel
	s.ttl = opts.RefreshTTL
	s.mu.Unlock()
	go s.runRefreshLoop(refreshCtx, opts.RefreshTTL)
}

// Close stops a running background refresh loop when one is active.
func (s *MetadataStore) Close() {
	if s == nil {
		return
	}
	s.mu.Lock()
	cancel := s.stop
	s.stop = nil
	s.ttl = 0
	s.mu.Unlock()
	if cancel != nil {
		cancel()
	}
}

// options returns a snapshot of the current store options.
func (s *MetadataStore) options() MetadataStoreOptions {
	if s == nil {
		return MetadataStoreOptions{}
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.opts
}

// ensureFresh refreshes stale metadata when the configured policy requires it.
func (s *MetadataStore) ensureFresh(ctx context.Context) error {
	if s == nil {
		return fmt.Errorf("metadata store is nil")
	}
	opts := s.options()
	if !opts.Enabled {
		return nil
	}
	state := s.currentState()
	if !s.needsRefresh(opts, state) {
		return nil
	}
	return s.Refresh(ctx)
}

// needsRefresh reports whether the current snapshot should be refreshed.
func (s *MetadataStore) needsRefresh(opts MetadataStoreOptions, state metadataCacheState) bool {
	if !opts.Enabled {
		return false
	}
	if strings.TrimSpace(state.SourceKind) == "" {
		return true
	}
	if opts.RefreshTTL <= 0 {
		return false
	}
	if state.LoadedAt.IsZero() {
		return true
	}
	return time.Since(state.LoadedAt) >= opts.RefreshTTL
}

// currentState returns a copy of the current cache state.
func (s *MetadataStore) currentState() metadataCacheState {
	if s == nil {
		return metadataCacheState{}
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.state
}

// runRefreshLoop refreshes metadata on a fixed TTL until the context is canceled.
func (s *MetadataStore) runRefreshLoop(ctx context.Context, ttl time.Duration) {
	ticker := time.NewTicker(ttl)
	defer ticker.Stop()
	_ = s.Refresh(ctx)
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			_ = s.Refresh(ctx)
		}
	}
}

// reload resolves metadata from cache, remote, or embedded sources.
func (s *MetadataStore) reload(ctx context.Context, opts MetadataStoreOptions) (MetadataSnapshot, metadataCacheState, error) {
	snapshot, state, err := s.loadCachedSnapshot()
	if err != nil {
		snapshot = MetadataSnapshot{}
		state = metadataCacheState{}
	}
	embeddedSnapshot, embeddedState, embeddedErr := s.embeddedSnapshot()
	if state.SourceKind == "embedded" || snapshot.SourceKind == "embedded" {
		// Cached embedded snapshots are only a persistence copy of a previous build's
		// embedded catalog. Always prefer the current process's embedded metadata so
		// restarts pick up newly built catalogs without manual cache deletion.
		snapshot = embeddedSnapshot
		state = embeddedState
	} else if snapshot.SourceKind == "" {
		snapshot = embeddedSnapshot
		state = embeddedState
	}
	if opts.Enabled {
		remoteSnapshot, remoteState, remoteErr := s.fetchRemoteSnapshot(ctx, opts, snapshot, state)
		if remoteErr == nil {
			snapshot = remoteSnapshot
			state = remoteState
			_ = s.writeCacheSnapshot(snapshot, state, opts)
		} else if snapshot.SourceKind == "" && embeddedErr != nil {
			return MetadataSnapshot{}, metadataCacheState{}, remoteErr
		}
	}
	if snapshot.SourceKind == "" {
		if embeddedErr != nil {
			return MetadataSnapshot{}, metadataCacheState{}, embeddedErr
		}
		snapshot = embeddedSnapshot
		state = embeddedState
	}
	if opts.CacheDir != "" && state.SourceKind == "embedded" {
		_ = s.writeCacheSnapshot(snapshot, state, opts)
	}
	return snapshot, state, nil
}

// embeddedSnapshot loads the embedded structured and pricing metadata.
func (s *MetadataStore) embeddedSnapshot() (MetadataSnapshot, metadataCacheState, error) {
	structured, err := loadEmbeddedStructuredModelAllowlist()
	if err != nil {
		return MetadataSnapshot{}, metadataCacheState{}, err
	}
	pricing, err := loadEmbeddedModelPricingCatalog()
	if err != nil {
		return MetadataSnapshot{}, metadataCacheState{}, err
	}
	now := time.Now().UTC()
	return MetadataSnapshot{
			Structured: structured,
			Pricing:    pricing,
			LoadedAt:   now,
			SourceKind: "embedded",
		}, metadataCacheState{
			SchemaVersion: 1,
			LoadedAt:      now,
			SourceKind:    "embedded",
		}, nil
}

// loadEmbeddedSnapshot seeds the current store state from embedded metadata.
func (s *MetadataStore) loadEmbeddedSnapshot() error {
	snapshot, state, err := s.embeddedSnapshot()
	if err != nil {
		return err
	}
	s.mu.Lock()
	s.snap = snapshot
	s.state = state
	s.mu.Unlock()
	return nil
}

// loadCachedSnapshot loads metadata from the configured cache directory when present.
func (s *MetadataStore) loadCachedSnapshot() (MetadataSnapshot, metadataCacheState, error) {
	opts := s.options()
	if strings.TrimSpace(opts.CacheDir) == "" {
		return MetadataSnapshot{}, metadataCacheState{}, fmt.Errorf("metadata cache dir is empty")
	}
	state, err := readMetadataCacheState(opts.CacheDir)
	if err != nil {
		return MetadataSnapshot{}, metadataCacheState{}, err
	}
	structured, err := readCachedStructuredModelAllowlist(opts.CacheDir)
	if err != nil {
		return MetadataSnapshot{}, metadataCacheState{}, err
	}
	pricing, err := readCachedModelPricingCatalog(opts.CacheDir)
	if err != nil {
		return MetadataSnapshot{}, metadataCacheState{}, err
	}
	if state.SourceKind == "" {
		state.SourceKind = "cache"
	}
	if state.LoadedAt.IsZero() {
		if info, statErr := os.Stat(filepath.Join(opts.CacheDir, metadataStructuredFileName)); statErr == nil {
			state.LoadedAt = info.ModTime().UTC()
		}
	}
	return MetadataSnapshot{
		Structured: structured,
		Pricing:    pricing,
		LoadedAt:   state.LoadedAt,
		SourceKind: state.SourceKind,
	}, state, nil
}

// fetchRemoteSnapshot fetches metadata from the configured remote URLs.
func (s *MetadataStore) fetchRemoteSnapshot(ctx context.Context, opts MetadataStoreOptions, currentSnapshot MetadataSnapshot, current metadataCacheState) (MetadataSnapshot, metadataCacheState, error) {
	structuredURL, pricingURL := s.resolveSourceURLs(opts)
	structured, structuredETag, structuredNotModified, err := fetchStructuredModelAllowlist(ctx, structuredURL, current.StructuredETag, opts.FetchTimeout)
	if err != nil {
		return MetadataSnapshot{}, metadataCacheState{}, err
	}
	pricing, pricingETag, pricingNotModified, err := fetchModelPricingCatalog(ctx, pricingURL, current.PricingETag, opts.FetchTimeout)
	if err != nil {
		return MetadataSnapshot{}, metadataCacheState{}, err
	}
	if structuredNotModified {
		structured = currentSnapshot.Structured
	}
	if pricingNotModified {
		pricing = currentSnapshot.Pricing
	}
	now := time.Now().UTC()
	snapshot := MetadataSnapshot{
		Structured: structured,
		Pricing:    pricing,
		LoadedAt:   now,
		SourceKind: "remote",
	}
	state := metadataCacheState{
		SchemaVersion:  1,
		LoadedAt:       now,
		SourceKind:     "remote",
		StructuredETag: structuredETag,
		PricingETag:    pricingETag,
		StructuredURL:  structuredURL,
		PricingURL:     pricingURL,
	}
	return snapshot, state, nil
}

// writeCacheSnapshot persists the current metadata snapshot to the cache directory.
func (s *MetadataStore) writeCacheSnapshot(snapshot MetadataSnapshot, state metadataCacheState, opts MetadataStoreOptions) error {
	if strings.TrimSpace(opts.CacheDir) == "" {
		return nil
	}
	if err := os.MkdirAll(opts.CacheDir, 0o700); err != nil {
		return fmt.Errorf("ensure metadata cache dir: %w", err)
	}
	if err := writeJSONFile(filepath.Join(opts.CacheDir, metadataStructuredFileName), snapshot.Structured); err != nil {
		return err
	}
	if err := writeJSONFile(filepath.Join(opts.CacheDir, metadataPricingFileName), snapshot.Pricing); err != nil {
		return err
	}
	state.SchemaVersion = 1
	state.LoadedAt = snapshot.LoadedAt
	if state.SourceKind == "" {
		state.SourceKind = snapshot.SourceKind
	}
	return writeJSONFile(filepath.Join(opts.CacheDir, metadataStateFileName), state)
}

// resolveSourceURLs resolves remote metadata URLs from the current options.
func (s *MetadataStore) resolveSourceURLs(opts MetadataStoreOptions) (string, string) {
	structuredURL := strings.TrimSpace(opts.StructuredURL)
	pricingURL := strings.TrimSpace(opts.PricingURL)
	base := strings.TrimSpace(opts.SourceBaseURL)
	if base == "" {
		base = defaultMetadataSourceBaseURL
	}
	if structuredURL == "" {
		structuredURL = joinMetadataURL(base, metadataStructuredFileName)
	}
	if pricingURL == "" {
		pricingURL = joinMetadataURL(base, metadataPricingFileName)
	}
	return structuredURL, pricingURL
}

// joinMetadataURL joins a base URL and relative metadata file name.
func joinMetadataURL(base string, rel string) string {
	base = strings.TrimSpace(base)
	rel = strings.TrimSpace(rel)
	if base == "" {
		return rel
	}
	joined, err := url.JoinPath(base, rel)
	if err != nil {
		return strings.TrimRight(base, "/") + "/" + strings.TrimLeft(rel, "/")
	}
	return joined
}

// fetchStructuredModelAllowlist fetches and validates one structured-model allowlist payload.
func fetchStructuredModelAllowlist(ctx context.Context, sourceURL string, etag string, timeout time.Duration) (StructuredModelAllowlist, string, bool, error) {
	raw, newETag, err := fetchRemoteJSON(ctx, sourceURL, etag, timeout)
	if err != nil {
		return StructuredModelAllowlist{}, "", false, err
	}
	if raw == nil {
		return StructuredModelAllowlist{}, newETag, true, nil
	}
	allowlist, err := decodeStructuredModelAllowlist(raw)
	if err != nil {
		return StructuredModelAllowlist{}, "", false, err
	}
	return allowlist, newETag, false, nil
}

// fetchModelPricingCatalog fetches and validates one pricing catalog payload.
func fetchModelPricingCatalog(ctx context.Context, sourceURL string, etag string, timeout time.Duration) (ModelPricingCatalog, string, bool, error) {
	raw, newETag, err := fetchRemoteJSON(ctx, sourceURL, etag, timeout)
	if err != nil {
		return ModelPricingCatalog{}, "", false, err
	}
	if raw == nil {
		return ModelPricingCatalog{}, newETag, true, nil
	}
	catalog, err := decodeModelPricingCatalog(raw)
	if err != nil {
		return ModelPricingCatalog{}, "", false, err
	}
	return catalog, newETag, false, nil
}

// fetchRemoteJSON downloads one JSON payload and returns nil data when the remote reply is 304.
func fetchRemoteJSON(ctx context.Context, sourceURL string, etag string, timeout time.Duration) ([]byte, string, error) {
	sourceURL = strings.TrimSpace(sourceURL)
	if sourceURL == "" {
		return nil, "", fmt.Errorf("metadata source url is empty")
	}
	requestCtx := ctx
	var cancel context.CancelFunc
	if timeout > 0 {
		requestCtx, cancel = context.WithTimeout(ctx, timeout)
		defer cancel()
	}
	request, err := http.NewRequestWithContext(requestCtx, http.MethodGet, sourceURL, nil)
	if err != nil {
		return nil, "", fmt.Errorf("build metadata request: %w", err)
	}
	request.Header.Set("Accept", "application/json")
	if strings.TrimSpace(etag) != "" {
		request.Header.Set("If-None-Match", etag)
	}
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		return nil, "", fmt.Errorf("fetch metadata %s: %w", sourceURL, err)
	}
	defer func() {
		_ = response.Body.Close()
	}()
	if response.StatusCode == http.StatusNotModified {
		return nil, strings.TrimSpace(response.Header.Get("ETag")), nil
	}
	if response.StatusCode < 200 || response.StatusCode >= 300 {
		return nil, "", fmt.Errorf("fetch metadata %s status %d", sourceURL, response.StatusCode)
	}
	raw, err := io.ReadAll(response.Body)
	if err != nil {
		return nil, "", fmt.Errorf("read metadata %s: %w", sourceURL, err)
	}
	return raw, strings.TrimSpace(response.Header.Get("ETag")), nil
}

// decodeStructuredModelAllowlist parses and validates one allowlist payload.
func decodeStructuredModelAllowlist(raw []byte) (StructuredModelAllowlist, error) {
	return LoadStructuredModelAllowlistFromJSON(raw)
}

// readMetadataCacheState reads the cache state payload when present.
func readMetadataCacheState(cacheDir string) (metadataCacheState, error) {
	statePath := filepath.Join(cacheDir, metadataStateFileName)
	raw, err := os.ReadFile(statePath)
	if err != nil {
		if os.IsNotExist(err) {
			return metadataCacheState{}, nil
		}
		return metadataCacheState{}, fmt.Errorf("read metadata cache state: %w", err)
	}
	var state metadataCacheState
	if err := json.Unmarshal(raw, &state); err != nil {
		return metadataCacheState{}, fmt.Errorf("decode metadata cache state: %w", err)
	}
	if state.SchemaVersion <= 0 {
		state.SchemaVersion = 1
	}
	return state, nil
}

// readCachedStructuredModelAllowlist reads one cached structured-model payload.
func readCachedStructuredModelAllowlist(cacheDir string) (StructuredModelAllowlist, error) {
	return readCachedAllowlist(filepath.Join(cacheDir, metadataStructuredFileName))
}

// readCachedAllowlist reads and validates a structured-model allowlist from disk.
func readCachedAllowlist(path string) (StructuredModelAllowlist, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			return StructuredModelAllowlist{}, fmt.Errorf("metadata cache file missing: %s", path)
		}
		return StructuredModelAllowlist{}, fmt.Errorf("read cached structured models: %w", err)
	}
	return decodeStructuredModelAllowlist(raw)
}

// readCachedModelPricingCatalog reads and validates one cached pricing catalog payload.
func readCachedModelPricingCatalog(cacheDir string) (ModelPricingCatalog, error) {
	path := filepath.Join(cacheDir, metadataPricingFileName)
	raw, err := os.ReadFile(path)
	if err != nil {
		if os.IsNotExist(err) {
			return ModelPricingCatalog{}, fmt.Errorf("metadata cache file missing: %s", path)
		}
		return ModelPricingCatalog{}, fmt.Errorf("read cached model pricing: %w", err)
	}
	return decodeModelPricingCatalog(raw)
}

// writeJSONFile writes one JSON payload to disk atomically.
func writeJSONFile(path string, value any) error {
	tmp := path + ".tmp"
	raw, err := json.MarshalIndent(value, "", "  ")
	if err != nil {
		return fmt.Errorf("encode metadata cache file %s: %w", path, err)
	}
	if err := os.WriteFile(tmp, raw, 0o600); err != nil {
		return fmt.Errorf("write metadata cache file %s: %w", tmp, err)
	}
	if err := os.Rename(tmp, path); err != nil {
		return fmt.Errorf("replace metadata cache file %s: %w", path, err)
	}
	return nil
}

// newMetadataStore constructs a store with the provided options and embedded fallback data.
func newMetadataStore(opts MetadataStoreOptions) *MetadataStore {
	store := &MetadataStore{}
	if err := store.ApplyOptions(opts); err != nil {
		// Keep the store usable even if options are incomplete; embedded fallback still works.
		store.mu.Lock()
		store.opts = MetadataStoreOptions{
			Enabled:           false,
			RefreshTTL:        defaultMetadataRefreshTTL,
			FetchTimeout:      defaultMetadataFetchTimeout,
			BackgroundRefresh: false,
		}
		store.mu.Unlock()
	}
	_ = store.loadEmbeddedSnapshot()
	return store
}
