// Package cli wires CLI commands to application services.
package cli

import (
	"os"
	"path/filepath"
	"testing"
)

// TestWriteEnvFile_SortsKeys verifies env entries are written in a stable order.
func TestWriteEnvFile_SortsKeys(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, ".env")

	entries := map[string]string{
		"ZETA":  "3",
		"ALPHA": "1",
		"MID":   "2",
	}
	if err := writeEnvFile(path, entries); err != nil {
		t.Fatalf("writeEnvFile: %v", err)
	}
	content, err := os.ReadFile(path)
	if err != nil {
		t.Fatalf("read env file: %v", err)
	}
	want := "ALPHA=1\nMID=2\nZETA=3\n"
	if string(content) != want {
		t.Fatalf("env file content = %q, want %q", string(content), want)
	}
	parsed, err := readEnvFile(path)
	if err != nil {
		t.Fatalf("readEnvFile: %v", err)
	}
	if parsed["ALPHA"] != "1" || parsed["MID"] != "2" || parsed["ZETA"] != "3" {
		t.Fatalf("parsed entries = %#v", parsed)
	}
}

// TestUpsertEnvEntry_WritesAndSetsEnv verifies upsert writes the file and sets process env.
func TestUpsertEnvEntry_WritesAndSetsEnv(t *testing.T) {
	dir := t.TempDir()
	t.Setenv(hyllaHomeEnv, dir)

	if err := upsertEnvEntry("HYLLA_TEST_API_KEY", "token"); err != nil {
		t.Fatalf("upsertEnvEntry: %v", err)
	}
	envPath, err := resolveHyllaEnvPath()
	if err != nil {
		t.Fatalf("resolveHyllaEnvPath: %v", err)
	}
	entries, err := readEnvFile(envPath)
	if err != nil {
		t.Fatalf("readEnvFile: %v", err)
	}
	if entries["HYLLA_TEST_API_KEY"] != "token" {
		t.Fatalf("env entry = %q, want %q", entries["HYLLA_TEST_API_KEY"], "token")
	}
	if got, ok := os.LookupEnv("HYLLA_TEST_API_KEY"); !ok || got != "token" {
		t.Fatalf("process env = %q, want %q", got, "token")
	}
}
