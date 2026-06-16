// Package config defines Hylla's application configuration: the typed Config
// value, its layered loader (built-in defaults overlaid by an optional
// .hylla/config.toml file overlaid by environment variables), and a fail-loud
// Validate. It is the single source of truth the CLI consults before wiring the
// DGraph storage adapter and the ingest runner.
//
// Layering order (lowest precedence first):
//
//  1. Built-in defaults (Default()).
//  2. .hylla/config.toml at the supplied path, if it exists. A missing file is
//     NOT an error — defaults stand. A present-but-malformed file IS an error
//     (fail loud, never silently fall back).
//  3. Environment variables (HYLLA_DGRAPH_ENDPOINT, HYLLA_DGRAPH_POOL_SIZE,
//     HYLLA_DGRAPH_CONNECT_TIMEOUT, HYLLA_LOG_LEVEL). A present-but-unparseable
//     env var IS an error.
//
// Validate is then run by Load so callers always receive a usable Config or a
// descriptive error — never a half-populated value.
package config

import (
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
	"time"

	toml "github.com/pelletier/go-toml/v2"
)

// Config is Hylla's fully-resolved application configuration. The zero value is
// NOT valid; obtain a Config via Load (or Default for the built-in baseline).
type Config struct {
	// DGraph carries the storage adapter's connection parameters.
	DGraph DGraphConfig

	// LogLevel selects log verbosity. One of: "debug", "info", "warn", "error".
	LogLevel string

	// DebriefsDir is the directory LoadRecipes scans for *.toml recipe files.
	// It defaults to ".hylla/debriefs/". A missing directory is not an error —
	// debriefs are optional (see internal/debrief.LoadRecipes).
	DebriefsDir string
}

// DGraphConfig mirrors the subset of the DGraph storage adapter's Config that
// the application owns. It is deliberately a distinct type from the adapter's
// own Config so the config package does not depend on the storage adapter
// (hexagonal boundary); the CLI maps this value onto dgraph.Config at wiring
// time.
type DGraphConfig struct {
	// Endpoint is the DGraph Alpha gRPC endpoint, e.g. "localhost:9080".
	Endpoint string

	// PoolSize bounds concurrent gRPC streams. Must be > 0.
	PoolSize int

	// ConnectTimeout bounds the initial schema-apply call. Must be > 0.
	ConnectTimeout time.Duration
}

// Default returns the built-in baseline configuration. These values are the
// lowest-precedence layer; a config file and environment variables overlay
// them. The defaults target a local Docker DGraph and are themselves valid
// (Default().Validate() == nil).
func Default() Config {
	return Config{
		DGraph: DGraphConfig{
			Endpoint:       "localhost:9080",
			PoolSize:       8,
			ConnectTimeout: 10 * time.Second,
		},
		LogLevel:    "info",
		DebriefsDir: ".hylla/debriefs/",
	}
}

// fileSchema is the on-disk TOML shape. Pointer fields distinguish "absent in
// file" (nil — leave the underlying default untouched) from "present" (overlay
// the value). ConnectTimeout is a string in the file (e.g. "10s") parsed via
// time.ParseDuration so operators write human durations rather than nanoseconds.
type fileSchema struct {
	DGraph struct {
		Endpoint       *string `toml:"endpoint"`
		PoolSize       *int    `toml:"pool_size"`
		ConnectTimeout *string `toml:"connect_timeout"`
	} `toml:"dgraph"`
	LogLevel    *string `toml:"log_level"`
	DebriefsDir *string `toml:"debriefs_dir"`
}

// Load resolves the effective configuration by overlaying, in increasing
// precedence: built-in defaults, the .hylla/config.toml at path (if it exists),
// then environment variables. The merged Config is validated before return;
// Load never returns an invalid Config alongside a nil error.
//
// path names the TOML file directly (e.g. ".hylla/config.toml"). A missing file
// is a non-error: defaults plus env overlay stand. Any other read error, a
// malformed-TOML file, or an unparseable env var fails loud with a wrapped
// error.
func Load(path string) (Config, error) {
	cfg := Default()

	if err := overlayFile(&cfg, path); err != nil {
		return Config{}, fmt.Errorf("config: load file %q: %w", path, err)
	}

	if err := overlayEnv(&cfg); err != nil {
		return Config{}, fmt.Errorf("config: overlay env: %w", err)
	}

	if err := cfg.Validate(); err != nil {
		return Config{}, fmt.Errorf("config: validate: %w", err)
	}

	return cfg, nil
}

// overlayFile reads the TOML file at path and overlays any present fields onto
// cfg. A non-existent file is a no-op (defaults stand); a malformed file or any
// other read error is returned. ConnectTimeout strings are parsed as Go
// durations.
func overlayFile(cfg *Config, path string) error {
	raw, err := os.ReadFile(path)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return nil
		}
		return fmt.Errorf("read: %w", err)
	}

	var fs fileSchema
	if err := toml.Unmarshal(raw, &fs); err != nil {
		return fmt.Errorf("decode TOML: %w", err)
	}

	if fs.DGraph.Endpoint != nil {
		cfg.DGraph.Endpoint = *fs.DGraph.Endpoint
	}
	if fs.DGraph.PoolSize != nil {
		cfg.DGraph.PoolSize = *fs.DGraph.PoolSize
	}
	if fs.DGraph.ConnectTimeout != nil {
		d, err := time.ParseDuration(*fs.DGraph.ConnectTimeout)
		if err != nil {
			return fmt.Errorf("dgraph.connect_timeout %q: %w", *fs.DGraph.ConnectTimeout, err)
		}
		cfg.DGraph.ConnectTimeout = d
	}
	if fs.LogLevel != nil {
		cfg.LogLevel = *fs.LogLevel
	}
	if fs.DebriefsDir != nil {
		cfg.DebriefsDir = *fs.DebriefsDir
	}

	return nil
}

// overlayEnv applies environment-variable overrides onto cfg. Each variable is
// optional; an unset variable leaves the lower layer intact. A set-but-malformed
// numeric or duration variable is a fail-loud error.
func overlayEnv(cfg *Config) error {
	if v, ok := os.LookupEnv("HYLLA_DGRAPH_ENDPOINT"); ok {
		cfg.DGraph.Endpoint = v
	}
	if v, ok := os.LookupEnv("HYLLA_DGRAPH_POOL_SIZE"); ok {
		n, err := strconv.Atoi(v)
		if err != nil {
			return fmt.Errorf("HYLLA_DGRAPH_POOL_SIZE %q: %w", v, err)
		}
		cfg.DGraph.PoolSize = n
	}
	if v, ok := os.LookupEnv("HYLLA_DGRAPH_CONNECT_TIMEOUT"); ok {
		d, err := time.ParseDuration(v)
		if err != nil {
			return fmt.Errorf("HYLLA_DGRAPH_CONNECT_TIMEOUT %q: %w", v, err)
		}
		cfg.DGraph.ConnectTimeout = d
	}
	if v, ok := os.LookupEnv("HYLLA_LOG_LEVEL"); ok {
		cfg.LogLevel = v
	}
	if v, ok := os.LookupEnv("HYLLA_DEBRIEFS_DIR"); ok {
		cfg.DebriefsDir = v
	}
	return nil
}

// validLogLevels is the closed set of accepted LogLevel values. A value outside
// this set is a validation error rather than a silent coercion.
var validLogLevels = map[string]struct{}{
	"debug": {},
	"info":  {},
	"warn":  {},
	"error": {},
}

// Validate returns a non-nil error if the resolved configuration violates any
// invariant: empty endpoint, non-positive pool size, non-positive connect
// timeout, or an unrecognized log level. Validate is pure — it inspects field
// values only, never touching the filesystem or network.
func (c Config) Validate() error {
	if c.DGraph.Endpoint == "" {
		return fmt.Errorf("dgraph.endpoint must be non-empty")
	}
	if c.DGraph.PoolSize <= 0 {
		return fmt.Errorf("dgraph.pool_size must be > 0, got %d", c.DGraph.PoolSize)
	}
	if c.DGraph.ConnectTimeout <= 0 {
		return fmt.Errorf("dgraph.connect_timeout must be > 0, got %v", c.DGraph.ConnectTimeout)
	}
	if _, ok := validLogLevels[c.LogLevel]; !ok {
		return fmt.Errorf("log_level %q invalid, want one of debug|info|warn|error", c.LogLevel)
	}
	return nil
}

// DefaultPath is the conventional location of the project-local config file,
// relative to the working directory. Callers may pass any path to Load; this is
// the documented default the CLI uses when no override flag is given.
const DefaultPath = ".hylla/config.toml"

// String renders a one-line, secret-free summary of the configuration suitable
// for diagnostic output. It deliberately omits nothing sensitive (the Config
// holds no secrets) and is stable for snapshot-style assertions.
func (c Config) String() string {
	var b strings.Builder
	fmt.Fprintf(&b, "endpoint=%s pool=%d connect_timeout=%s log=%s",
		c.DGraph.Endpoint, c.DGraph.PoolSize, c.DGraph.ConnectTimeout, c.LogLevel)
	return b.String()
}
