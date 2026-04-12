// Package cli wires CLI commands to application services.
package cli

import (
	"bufio"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
)

const (
	// hyllaHomeEnv overrides the Hylla home directory.
	hyllaHomeEnv = "HYLLA_HOME"
	// hyllaMetadataCacheDirName is the default metadata cache directory under one runtime root.
	hyllaMetadataCacheDirName = "metadata-cache"
	// hyllaEnvFileName is the default filename for local env overrides.
	hyllaEnvFileName = ".env"
)

var envVarNamePattern = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]*$`)

// resolveHyllaHomeDir returns the base directory for Hylla runtime files.
func resolveHyllaHomeDir() (string, error) {
	if override := strings.TrimSpace(os.Getenv(hyllaHomeEnv)); override != "" {
		return filepath.Clean(override), nil
	}
	home, err := os.UserHomeDir()
	if err != nil {
		return "", fmt.Errorf("resolve hylla home: %w", err)
	}
	return filepath.Join(home, ".hylla"), nil
}

// resolveHyllaEnvPath returns the env file path scoped to one resolved config/runtime root.
func resolveHyllaEnvPath(configPath string) (string, error) {
	return runtimePathForConfigPath(configPath, hyllaEnvFileName)
}

// resolveHyllaMetadataCacheDir returns the metadata cache directory scoped to one resolved config/runtime root.
func resolveHyllaMetadataCacheDir(configPath string) (string, error) {
	return runtimePathForConfigPath(configPath, hyllaCacheDirName, hyllaMetadataCacheDirName)
}

// loadHyllaEnvFile loads one runtime-scoped env file into process env when not already set.
func loadHyllaEnvFile(configPath string) error {
	envPath, err := resolveHyllaEnvPath(configPath)
	if err != nil {
		return err
	}
	if !fileExists(envPath) {
		return nil
	}
	entries, err := readEnvFile(envPath)
	if err != nil {
		return err
	}
	for key, value := range entries {
		if _, exists := os.LookupEnv(key); exists {
			continue
		}
		if err := os.Setenv(key, value); err != nil {
			return fmt.Errorf("set env %s: %w", key, err)
		}
	}
	return nil
}

// readEnvFile parses a dotenv-style file into a key/value map.
func readEnvFile(path string) (map[string]string, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, fmt.Errorf("open env file: %w", err)
	}
	defer func() {
		_ = file.Close()
	}()

	entries := map[string]string{}
	scanner := bufio.NewScanner(file)
	lineNum := 0
	for scanner.Scan() {
		lineNum++
		line := strings.TrimSpace(scanner.Text())
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		line = strings.TrimSpace(strings.TrimPrefix(line, "export "))
		if line == "" {
			continue
		}
		parts := strings.SplitN(line, "=", 2)
		if len(parts) != 2 {
			return nil, fmt.Errorf("parse env file %s:%d: missing '='", path, lineNum)
		}
		key := strings.TrimSpace(parts[0])
		value := strings.TrimSpace(parts[1])
		if key == "" {
			return nil, fmt.Errorf("parse env file %s:%d: empty key", path, lineNum)
		}
		value = trimEnvValue(value)
		entries[key] = value
	}
	if err := scanner.Err(); err != nil {
		return nil, fmt.Errorf("read env file: %w", err)
	}
	return entries, nil
}

// writeEnvFile writes env entries to a dotenv-style file.
func writeEnvFile(path string, entries map[string]string) error {
	if entries == nil {
		entries = map[string]string{}
	}
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return fmt.Errorf("ensure env dir: %w", err)
	}
	keys := make([]string, 0, len(entries))
	for key := range entries {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	builder := strings.Builder{}
	for _, key := range keys {
		value := entries[key]
		builder.WriteString(key)
		builder.WriteString("=")
		builder.WriteString(value)
		builder.WriteString("\n")
	}
	if err := os.WriteFile(path, []byte(builder.String()), 0o600); err != nil {
		return fmt.Errorf("write env file: %w", err)
	}
	return nil
}

// upsertEnvEntry updates a single env entry in the runtime-scoped Hylla env file.
func upsertEnvEntry(configPath string, key, value string) error {
	envPath, err := resolveHyllaEnvPath(configPath)
	if err != nil {
		return err
	}
	entries := map[string]string{}
	if fileExists(envPath) {
		entries, err = readEnvFile(envPath)
		if err != nil {
			return err
		}
	}
	entries[key] = value
	if err := writeEnvFile(envPath, entries); err != nil {
		return err
	}
	if err := os.Setenv(key, value); err != nil {
		return fmt.Errorf("set env %s: %w", key, err)
	}
	return nil
}

// trimEnvValue removes surrounding quotes from env values.
func trimEnvValue(value string) string {
	value = strings.TrimSpace(value)
	if len(value) >= 2 {
		if (value[0] == '"' && value[len(value)-1] == '"') || (value[0] == '\'' && value[len(value)-1] == '\'') {
			return value[1 : len(value)-1]
		}
	}
	return value
}

// isEnvVarName reports whether a string is a valid environment variable name.
func isEnvVarName(value string) bool {
	return envVarNamePattern.MatchString(value)
}
