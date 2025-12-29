// Package structural orchestrates structural ingest for code.
package structural

import (
	"bufio"
	"fmt"
	"os"
	"path/filepath"
	"strings"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// localModuleVersion labels replace directives that point to local paths.
const localModuleVersion = "local"

// loadModuleVersions parses go.mod files for module version lookups.
func loadModuleVersions(files []golang.File) (map[string]map[string]string, error) {
	if len(files) == 0 {
		return map[string]map[string]string{}, nil
	}
	byModulePath := make(map[string]map[string]string)
	seenRoots := make(map[string]struct{})
	for _, file := range files {
		root, err := findModuleRoot(file.Path)
		if err != nil {
			return nil, err
		}
		if root == "" {
			continue
		}
		if _, ok := seenRoots[root]; ok {
			continue
		}
		seenRoots[root] = struct{}{}
		goModPath := filepath.Join(root, "go.mod")
		if !fileExists(goModPath) {
			continue
		}
		modulePath, _, versions, err := parseGoMod(goModPath)
		if err != nil {
			return nil, err
		}
		if modulePath == "" {
			continue
		}
		byModulePath[modulePath] = versions
	}
	return byModulePath, nil
}

// parseGoMod extracts module path, Go version, and module version data from go.mod.
func parseGoMod(path string) (string, string, map[string]string, error) {
	if strings.TrimSpace(path) == "" {
		return "", "", nil, fmt.Errorf("go.mod path is empty")
	}
	file, err := os.Open(path)
	if err != nil {
		return "", "", nil, fmt.Errorf("open go.mod: %w", err)
	}
	defer func() {
		_ = file.Close()
	}()

	var (
		modulePath string
		goVersion  string
		mode       string
		versions   = make(map[string]string)
	)
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		line := strings.TrimSpace(stripInlineComment(scanner.Text()))
		if line == "" {
			continue
		}
		if line == ")" {
			mode = ""
			continue
		}
		if strings.HasPrefix(line, "require (") {
			mode = "require"
			continue
		}
		if strings.HasPrefix(line, "replace (") {
			mode = "replace"
			continue
		}
		if strings.HasPrefix(line, "module ") {
			fields := strings.Fields(line)
			if len(fields) >= 2 {
				modulePath = fields[1]
			}
			continue
		}
		if strings.HasPrefix(line, "go ") {
			fields := strings.Fields(line)
			if len(fields) >= 2 {
				goVersion = fields[1]
			}
			continue
		}
		switch {
		case strings.HasPrefix(line, "require "):
			parseRequireLine(strings.TrimPrefix(line, "require "), versions)
		case strings.HasPrefix(line, "replace "):
			parseReplaceLine(strings.TrimPrefix(line, "replace "), versions)
		case mode == "require":
			parseRequireLine(line, versions)
		case mode == "replace":
			parseReplaceLine(line, versions)
		}
	}
	if err := scanner.Err(); err != nil {
		return "", "", nil, fmt.Errorf("scan go.mod: %w", err)
	}
	return modulePath, goVersion, versions, nil
}

// stripInlineComment removes trailing // comments from a line.
func stripInlineComment(line string) string {
	if idx := strings.Index(line, "//"); idx >= 0 {
		return line[:idx]
	}
	return line
}

// parseRequireLine records a module requirement line.
func parseRequireLine(line string, versions map[string]string) {
	fields := strings.Fields(line)
	if len(fields) < 2 {
		return
	}
	modulePath := fields[0]
	version := fields[1]
	if modulePath == "" || version == "" {
		return
	}
	versions[modulePath] = version
}

// parseReplaceLine records a module replacement line.
func parseReplaceLine(line string, versions map[string]string) {
	if strings.TrimSpace(line) == "" {
		return
	}
	parts := strings.SplitN(line, "=>", 2)
	if len(parts) != 2 {
		return
	}
	left := strings.Fields(strings.TrimSpace(parts[0]))
	right := strings.Fields(strings.TrimSpace(parts[1]))
	if len(left) == 0 || len(right) == 0 {
		return
	}
	oldPath := left[0]
	if oldPath == "" {
		return
	}
	newPath := right[0]
	version := ""
	if len(right) > 1 {
		version = right[1]
	}
	if version == "" && isLocalPath(newPath) {
		version = localModuleVersion
	}
	if version == "" {
		return
	}
	versions[oldPath] = version
}

// isLocalPath reports whether a replacement path points to local filesystem.
func isLocalPath(path string) bool {
	if path == "" {
		return false
	}
	if strings.HasPrefix(path, "./") || strings.HasPrefix(path, "../") {
		return true
	}
	return filepath.IsAbs(path)
}
