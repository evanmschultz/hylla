package config_test

import (
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/evanmschultz/hylla/internal/config"
)

// TestLoad_Defaults_WhenNoFileNoEnv verifies that with no config file present
// and no environment overrides set, Load returns the built-in defaults and they
// pass validation.
func TestLoad_Defaults_WhenNoFileNoEnv(t *testing.T) {
	clearEnv(t)
	// A path inside a fresh temp dir that does not exist.
	missing := filepath.Join(t.TempDir(), "absent", "config.toml")

	got, err := config.Load(missing)
	if err != nil {
		t.Fatalf("Load(missing) returned error: %v", err)
	}

	want := config.Default()
	if got != want {
		t.Fatalf("Load(missing) = %+v, want defaults %+v", got, want)
	}
}

// TestLoad_FileOverlay_OverridesDefaults verifies a present config file overlays
// only the fields it sets, leaving unset fields at their default values, and
// that a duration string is parsed.
func TestLoad_FileOverlay_OverridesDefaults(t *testing.T) {
	clearEnv(t)
	dir := t.TempDir()
	path := filepath.Join(dir, "config.toml")
	body := "" +
		"log_level = \"debug\"\n" +
		"[dgraph]\n" +
		"endpoint = \"db.example.com:9080\"\n" +
		"connect_timeout = \"30s\"\n"
	if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}

	got, err := config.Load(path)
	if err != nil {
		t.Fatalf("Load returned error: %v", err)
	}

	if got.DGraph.Endpoint != "db.example.com:9080" {
		t.Errorf("Endpoint = %q, want overridden value", got.DGraph.Endpoint)
	}
	if got.DGraph.ConnectTimeout != 30*time.Second {
		t.Errorf("ConnectTimeout = %v, want 30s", got.DGraph.ConnectTimeout)
	}
	if got.LogLevel != "debug" {
		t.Errorf("LogLevel = %q, want debug", got.LogLevel)
	}
	// PoolSize was not set in the file: it must retain the default.
	if got.DGraph.PoolSize != config.Default().DGraph.PoolSize {
		t.Errorf("PoolSize = %d, want default %d", got.DGraph.PoolSize, config.Default().DGraph.PoolSize)
	}
}

// TestLoad_EnvOverlay_BeatsFileAndDefaults verifies env vars take highest
// precedence, overlaying both defaults and file values.
func TestLoad_EnvOverlay_BeatsFileAndDefaults(t *testing.T) {
	clearEnv(t)
	dir := t.TempDir()
	path := filepath.Join(dir, "config.toml")
	if err := os.WriteFile(path, []byte("[dgraph]\nendpoint = \"file.example:9080\"\n"), 0o600); err != nil {
		t.Fatalf("write config: %v", err)
	}

	t.Setenv("HYLLA_DGRAPH_ENDPOINT", "env.example:9080")
	t.Setenv("HYLLA_DGRAPH_POOL_SIZE", "32")
	t.Setenv("HYLLA_DGRAPH_CONNECT_TIMEOUT", "5s")
	t.Setenv("HYLLA_LOG_LEVEL", "warn")

	got, err := config.Load(path)
	if err != nil {
		t.Fatalf("Load returned error: %v", err)
	}

	if got.DGraph.Endpoint != "env.example:9080" {
		t.Errorf("Endpoint = %q, want env override", got.DGraph.Endpoint)
	}
	if got.DGraph.PoolSize != 32 {
		t.Errorf("PoolSize = %d, want 32", got.DGraph.PoolSize)
	}
	if got.DGraph.ConnectTimeout != 5*time.Second {
		t.Errorf("ConnectTimeout = %v, want 5s", got.DGraph.ConnectTimeout)
	}
	if got.LogLevel != "warn" {
		t.Errorf("LogLevel = %q, want warn", got.LogLevel)
	}
}

// TestLoad_Errors_OnInvalidInputs exercises the fail-loud paths: malformed TOML,
// unparseable env values, and a config that fails validation.
func TestLoad_Errors_OnInvalidInputs(t *testing.T) {
	tests := []struct {
		name  string
		write string // file body; "" means no file written
		env   map[string]string
	}{
		{
			name:  "malformed TOML",
			write: "this is = = not valid toml",
		},
		{
			name: "bad pool size env",
			env:  map[string]string{"HYLLA_DGRAPH_POOL_SIZE": "not-a-number"},
		},
		{
			name: "bad timeout env",
			env:  map[string]string{"HYLLA_DGRAPH_CONNECT_TIMEOUT": "10banana"},
		},
		{
			name: "invalid log level survives to validation",
			env:  map[string]string{"HYLLA_LOG_LEVEL": "screaming"},
		},
		{
			name: "non-positive pool size fails validation",
			env:  map[string]string{"HYLLA_DGRAPH_POOL_SIZE": "0"},
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			clearEnv(t)
			path := filepath.Join(t.TempDir(), "config.toml")
			if tc.write != "" {
				if err := os.WriteFile(path, []byte(tc.write), 0o600); err != nil {
					t.Fatalf("write config: %v", err)
				}
			} else {
				path = filepath.Join(t.TempDir(), "absent.toml")
			}
			for k, v := range tc.env {
				t.Setenv(k, v)
			}

			if _, err := config.Load(path); err == nil {
				t.Fatalf("Load(%s) = nil error, want failure", tc.name)
			}
		})
	}
}

// TestValidate_RejectsBadFields checks Validate directly against hand-built
// invalid Configs to assert each invariant has its own error path.
func TestValidate_RejectsBadFields(t *testing.T) {
	base := config.Default()
	tests := []struct {
		name   string
		mutate func(c *config.Config)
	}{
		{"empty endpoint", func(c *config.Config) { c.DGraph.Endpoint = "" }},
		{"zero pool", func(c *config.Config) { c.DGraph.PoolSize = 0 }},
		{"negative timeout", func(c *config.Config) { c.DGraph.ConnectTimeout = -1 }},
		{"bad log level", func(c *config.Config) { c.LogLevel = "loud" }},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			c := base
			tc.mutate(&c)
			if err := c.Validate(); err == nil {
				t.Fatalf("Validate() = nil, want error for %s", tc.name)
			}
		})
	}

	if err := base.Validate(); err != nil {
		t.Fatalf("Default().Validate() = %v, want nil", err)
	}
}

// TestConfig_String_IsStable asserts the diagnostic String form contains the
// resolved field values.
func TestConfig_String_IsStable(t *testing.T) {
	c := config.Default()
	got := c.String()
	want := "endpoint=localhost:9080 pool=8 connect_timeout=10s log=info"
	if got != want {
		t.Fatalf("String() = %q, want %q", got, want)
	}
}

// clearEnv removes every HYLLA_* override for the duration of a test so a stray
// ambient variable cannot pollute a defaults/file assertion. t.Setenv restores
// originals at test end.
func clearEnv(t *testing.T) {
	t.Helper()
	for _, k := range []string{
		"HYLLA_DGRAPH_ENDPOINT",
		"HYLLA_DGRAPH_POOL_SIZE",
		"HYLLA_DGRAPH_CONNECT_TIMEOUT",
		"HYLLA_LOG_LEVEL",
		"HYLLA_DEBRIEFS_DIR",
	} {
		t.Setenv(k, "")
		os.Unsetenv(k)
	}
}

// TestLoad_DebriefsDir_DefaultAndOverride verifies that DebriefsDir defaults to
// ".hylla/debriefs/" and can be overridden via both a TOML file key
// (debriefs_dir) and the HYLLA_DEBRIEFS_DIR environment variable.
func TestLoad_DebriefsDir_DefaultAndOverride(t *testing.T) {
	t.Run("default", func(t *testing.T) {
		clearEnv(t)
		missing := filepath.Join(t.TempDir(), "absent.toml")

		got, err := config.Load(missing)
		if err != nil {
			t.Fatalf("Load(missing) = %v, want nil", err)
		}
		if got.DebriefsDir != ".hylla/debriefs/" {
			t.Errorf("DebriefsDir = %q, want .hylla/debriefs/", got.DebriefsDir)
		}
	})

	t.Run("file override", func(t *testing.T) {
		clearEnv(t)
		dir := t.TempDir()
		path := filepath.Join(dir, "config.toml")
		body := "debriefs_dir = \"/custom/debriefs\"\n"
		if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
			t.Fatalf("write config: %v", err)
		}

		got, err := config.Load(path)
		if err != nil {
			t.Fatalf("Load = %v, want nil", err)
		}
		if got.DebriefsDir != "/custom/debriefs" {
			t.Errorf("DebriefsDir = %q, want /custom/debriefs", got.DebriefsDir)
		}
	})

	t.Run("env override", func(t *testing.T) {
		clearEnv(t)
		t.Setenv("HYLLA_DEBRIEFS_DIR", "/env/debriefs")
		missing := filepath.Join(t.TempDir(), "absent.toml")

		got, err := config.Load(missing)
		if err != nil {
			t.Fatalf("Load = %v, want nil", err)
		}
		if got.DebriefsDir != "/env/debriefs" {
			t.Errorf("DebriefsDir = %q, want /env/debriefs", got.DebriefsDir)
		}
	})
}
