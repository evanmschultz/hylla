// Package structural orchestrates structural ingest for code.
package structural

import (
	"fmt"
	"path/filepath"
	"strings"
)

// normalizeStoredFilePath returns one stable file path for persisted block metadata.
func normalizeStoredFilePath(rootDir string, path string) (string, error) {
	path = strings.TrimSpace(path)
	if path == "" {
		return "", nil
	}

	normalizedRoot := ""
	if strings.TrimSpace(rootDir) != "" {
		absRoot, err := filepath.Abs(strings.TrimSpace(rootDir))
		if err != nil {
			return "", fmt.Errorf("abs root: %w", err)
		}
		normalizedRoot = filepath.Clean(absRoot)
	}

	candidate := path
	if filepath.IsAbs(candidate) {
		absPath, err := filepath.Abs(candidate)
		if err != nil {
			return "", fmt.Errorf("abs path: %w", err)
		}
		candidate = filepath.Clean(absPath)
	} else if normalizedRoot != "" {
		candidate = filepath.Clean(filepath.Join(normalizedRoot, candidate))
	} else {
		candidate = filepath.Clean(candidate)
	}

	if normalizedRoot != "" {
		rel, err := filepath.Rel(normalizedRoot, candidate)
		if err == nil {
			rel = filepath.Clean(rel)
			if rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
				return filepath.ToSlash(rel), nil
			}
		}
	}

	return filepath.ToSlash(candidate), nil
}

// normalizeStoredFilePathVariants returns canonical and legacy lookup forms for one file path.
func normalizeStoredFilePathVariants(rootDir string, path string) ([]string, error) {
	path = strings.TrimSpace(path)
	if path == "" {
		return nil, nil
	}

	canonical, err := normalizeStoredFilePath(rootDir, path)
	if err != nil {
		return nil, err
	}
	variants := make([]string, 0, 2)
	seen := make(map[string]struct{}, 2)
	add := func(value string) {
		value = filepath.ToSlash(filepath.Clean(strings.TrimSpace(value)))
		if value == "" {
			return
		}
		if _, ok := seen[value]; ok {
			return
		}
		seen[value] = struct{}{}
		variants = append(variants, value)
	}
	add(canonical)

	if filepath.IsAbs(path) {
		absPath, err := filepath.Abs(path)
		if err != nil {
			return nil, fmt.Errorf("abs path: %w", err)
		}
		add(absPath)
		return variants, nil
	}

	if strings.TrimSpace(rootDir) == "" {
		return variants, nil
	}
	absRoot, err := filepath.Abs(strings.TrimSpace(rootDir))
	if err != nil {
		return nil, fmt.Errorf("abs root: %w", err)
	}
	add(filepath.Join(absRoot, path))
	return variants, nil
}

// normalizeStoredFilePaths normalizes file paths for storage filters and legacy metadata lookups.
func normalizeStoredFilePaths(rootDir string, paths []string) ([]string, error) {
	normalized := make([]string, 0, len(paths))
	seen := make(map[string]struct{}, len(paths))
	for _, path := range paths {
		variants, err := normalizeStoredFilePathVariants(rootDir, path)
		if err != nil {
			return nil, err
		}
		for _, value := range variants {
			if _, ok := seen[value]; ok {
				continue
			}
			seen[value] = struct{}{}
			normalized = append(normalized, value)
		}
	}
	return normalized, nil
}

// normalizeStoredFilePathSet normalizes file paths into a membership set.
func normalizeStoredFilePathSet(rootDir string, paths []string) (map[string]struct{}, error) {
	values, err := normalizeStoredFilePaths(rootDir, paths)
	if err != nil {
		return nil, err
	}
	set := make(map[string]struct{}, len(values))
	for _, value := range values {
		set[value] = struct{}{}
	}
	return set, nil
}
