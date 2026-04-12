// Package cli wires CLI commands to application services.
package cli

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

const (
	// hyllaCacheDirName is the runtime cache directory rooted under one runtime home.
	hyllaCacheDirName = "cache"
	// hyllaLogsDirName is the runtime log directory rooted under one runtime home.
	hyllaLogsDirName = "logs"
	// codexHomeDirName is the conventional per-user Codex home directory.
	codexHomeDirName = ".codex"
)

// runtimeRootForConfigPath resolves the runtime root that owns env, logs, caches, and runtime state.
func runtimeRootForConfigPath(configPath string) (string, error) {
	configPath = strings.TrimSpace(configPath)
	if configPath == "" {
		return resolveHyllaHomeDir()
	}
	if !filepath.IsAbs(configPath) {
		abs, err := filepath.Abs(configPath)
		if err != nil {
			return "", fmt.Errorf("resolve runtime root: %w", err)
		}
		configPath = abs
	}
	return filepath.Dir(filepath.Clean(configPath)), nil
}

// runtimePathForConfigPath joins path elements beneath the runtime root for one resolved config path.
func runtimePathForConfigPath(configPath string, elems ...string) (string, error) {
	root, err := runtimeRootForConfigPath(configPath)
	if err != nil {
		return "", err
	}
	parts := make([]string, 0, len(elems)+1)
	parts = append(parts, root)
	parts = append(parts, elems...)
	return filepath.Join(parts...), nil
}

// isHomeRuntimeConfigPath reports whether one config resolves to the per-user home runtime.
func isHomeRuntimeConfigPath(configPath string) bool {
	runtimeRoot, err := runtimeRootForConfigPath(configPath)
	if err != nil {
		return false
	}
	homeRoot, err := resolveHyllaHomeDir()
	if err != nil {
		return false
	}
	return filepath.Clean(runtimeRoot) == filepath.Clean(homeRoot)
}

// resolveHomeCodexConfigPath returns the per-user Codex config path used by stable installs.
func resolveHomeCodexConfigPath() (string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return "", fmt.Errorf("resolve codex home: %w", err)
	}
	return filepath.Join(home, codexHomeDirName, codexConfigFileName), nil
}
