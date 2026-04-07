// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"

	golang "github.com/evanmschultz/hylla/internal/lang/go"
)

// declKey identifies a declaration by file and name position.
type declKey struct {
	URI    string
	Line   int
	Column int
}

// referenceIndex caches reference results keyed by declaration position.
type referenceIndex map[declKey][]golang.Reference

// declKeyFor derives a stable key for a declaration in a file.
func declKeyFor(fileURI string, decl golang.Decl) declKey {
	return declKey{
		URI:    fileURI,
		Line:   decl.NameRange.Start.Line,
		Column: decl.NameRange.Start.Column,
	}
}

// expandFileSet expands seed files to include full packages and reference origins.
func (s *Service) expandFileSet(ctx context.Context, seed []string, target buildTarget) ([]golang.File, referenceIndex, []string, map[string]golang.PackageInfo, *typeIndex, error) {
	if s == nil {
		return nil, nil, nil, nil, nil, fmt.Errorf("service is nil")
	}
	if len(seed) == 0 {
		return nil, nil, nil, nil, nil, nil
	}
	roots, err := moduleRoots(seed)
	if err != nil {
		return nil, nil, nil, nil, nil, err
	}
	fileSet, err := packageFileSet(seed)
	if err != nil {
		return nil, nil, nil, nil, nil, err
	}
	typeIndex, err := buildTypeIndex(ctx, roots, target)
	if err != nil {
		return nil, nil, nil, nil, nil, err
	}

	for {
		paths := sortedPaths(fileSet)
		paths = filterActivePaths(paths, typeIndex, target)
		if len(paths) == 0 {
			return nil, make(referenceIndex), roots, typeIndex.pkgInfoByURI, typeIndex, nil
		}
		files, err := s.parser.ParseFiles(ctx, paths)
		if err != nil {
			return nil, nil, nil, nil, nil, fmt.Errorf("parse files: %w", err)
		}
		refs := make(referenceIndex)
		newDirs := make(map[string]struct{})
		for _, file := range files {
			for _, decl := range file.Decls {
				if decl.Name == "" || decl.Name == "_" || isZeroRange(decl.NameRange) {
					continue
				}
				key := declKeyFor(file.URI, decl)
				locations, ok := typeIndex.References(key)
				if !ok {
					if shouldSkipInactiveCustomTaggedLookup(file, typeIndex, target) {
						refs[key] = nil
						continue
					}
					locations, err = s.lsp.References(ctx, file.URI, decl.NameRange.Start)
					if err != nil {
						if isReferenceBuildConstraintError(err) {
							refs[key] = nil
							continue
						}
						return nil, nil, nil, nil, nil, fmt.Errorf("references: %w", err)
					}
				}
				refs[key] = locations
				for _, ref := range locations {
					refPath, err := golang.PathFromURI(ref.URI)
					if err != nil {
						return nil, nil, nil, nil, nil, fmt.Errorf("reference path: %w", err)
					}
					absRefPath, err := filepath.Abs(refPath)
					if err != nil {
						return nil, nil, nil, nil, nil, fmt.Errorf("abs reference path: %w", err)
					}
					refPath = absRefPath
					if !isUnderRoots(refPath, roots) {
						continue
					}
					if _, ok := fileSet[refPath]; ok {
						continue
					}
					newDirs[filepath.Dir(refPath)] = struct{}{}
				}
			}
			typedUses := typeIndex.ObjectUses(file.URI)
			if pkgInfo, ok := typeIndex.PackageInfo(file.URI); ok {
				for _, use := range typedUses {
					importPath := importPathForObject(use.Object)
					if classifyImportPath(importPath, pkgInfo.ModulePath) != importProject {
						continue
					}
					def, defPkg, ok, err := typeIndex.ResolveDefinition(ctx, file.URI, use.Position)
					if err != nil {
						return nil, nil, nil, nil, nil, fmt.Errorf("definition for project dependency: %w", err)
					}
					if !ok || strings.TrimSpace(def.URI) == "" {
						continue
					}
					if resolved := strings.TrimSpace(def.PackageImportPath); resolved != "" {
						importPath = resolved
					}
					if resolved := strings.TrimSpace(defPkg.ImportPath); resolved != "" {
						importPath = resolved
					}
					if classifyImportPath(importPath, pkgInfo.ModulePath) != importProject {
						continue
					}
					defPath, err := golang.PathFromURI(def.URI)
					if err != nil {
						return nil, nil, nil, nil, nil, fmt.Errorf("definition path: %w", err)
					}
					absDefPath, err := filepath.Abs(defPath)
					if err != nil {
						return nil, nil, nil, nil, nil, fmt.Errorf("abs definition path: %w", err)
					}
					defPath = absDefPath
					if !isUnderRoots(defPath, roots) {
						continue
					}
					if _, ok := fileSet[defPath]; ok {
						continue
					}
					newDirs[filepath.Dir(defPath)] = struct{}{}
				}
			}
			if len(typedUses) > 0 || len(file.Source) == 0 || typeIndex.IsActivePath(file.Path) || shouldSkipInactiveCustomTaggedLookup(file, typeIndex, target) {
				continue
			}
			astFile, err := golang.ParseAST(file.Path, file.Source)
			if err != nil {
				return nil, nil, nil, nil, nil, fmt.Errorf("parse AST for inactive dependency expansion: %w", err)
			}
			for _, pos := range astIdentifierPositions(astFile) {
				def, err := s.lsp.Definition(ctx, file.URI, pos)
				if err != nil {
					if isDefinitionInactiveFileError(err) {
						continue
					}
					return nil, nil, nil, nil, nil, fmt.Errorf("definition for inactive project dependency: %w", err)
				}
				if strings.TrimSpace(def.URI) == "" {
					continue
				}
				defPath, err := golang.PathFromURI(def.URI)
				if err != nil {
					return nil, nil, nil, nil, nil, fmt.Errorf("inactive definition path: %w", err)
				}
				absDefPath, err := filepath.Abs(defPath)
				if err != nil {
					return nil, nil, nil, nil, nil, fmt.Errorf("abs inactive definition path: %w", err)
				}
				defPath = absDefPath
				if !isUnderRoots(defPath, roots) {
					continue
				}
				if _, ok := fileSet[defPath]; ok {
					continue
				}
				newDirs[filepath.Dir(defPath)] = struct{}{}
			}
		}
		if len(newDirs) == 0 {
			return files, refs, roots, typeIndex.pkgInfoByURI, typeIndex, nil
		}
		if err := addGoFilesFromDirs(fileSet, newDirs); err != nil {
			return nil, nil, nil, nil, nil, err
		}
	}
}

// filterActivePaths restricts parse candidates to files selected by the active build target.
func filterActivePaths(paths []string, index *typeIndex, target buildTarget) []string {
	if !target.Enabled() || index == nil {
		return paths
	}
	filtered := make([]string, 0, len(paths))
	for _, path := range paths {
		if index.IsActivePath(path) {
			filtered = append(filtered, path)
		}
	}
	return filtered
}

// shouldSkipInactiveCustomTaggedLookup reports whether an LSP lookup would be a dead end because the file only needs missing custom tags.
func shouldSkipInactiveCustomTaggedLookup(file golang.File, index *typeIndex, target buildTarget) bool {
	if index == nil || strings.TrimSpace(file.Path) == "" || index.IsActivePath(file.Path) {
		return false
	}
	if len(file.Source) == 0 {
		return false
	}
	return golang.IsInactiveForCustomBuildTags(file.Path, file.Source, target.Tags)
}

// inactiveCustomTaggedFileURIs returns URIs whose build constraints are inactive specifically because required custom tags are missing.
func inactiveCustomTaggedFileURIs(files []golang.File, index *typeIndex, target buildTarget) map[string]struct{} {
	if len(files) == 0 || index == nil {
		return nil
	}
	uris := make(map[string]struct{})
	for _, file := range files {
		if strings.TrimSpace(file.URI) == "" {
			continue
		}
		if !shouldSkipInactiveCustomTaggedLookup(file, index, target) {
			continue
		}
		uris[file.URI] = struct{}{}
	}
	if len(uris) == 0 {
		return nil
	}
	return uris
}

// isReferenceBuildConstraintError reports whether a reference error is build-constraint related.
func isReferenceBuildConstraintError(err error) bool {
	if err == nil {
		return false
	}
	msg := strings.ToLower(err.Error())
	return strings.Contains(msg, "build constraints exclude") ||
		strings.Contains(msg, "no packages found") ||
		strings.Contains(msg, "no package found") ||
		strings.Contains(msg, "no package metadata for file") ||
		strings.Contains(msg, "excluded by build tags") ||
		strings.Contains(msg, "no go files") ||
		strings.Contains(msg, "no go files in")
}

// packageFileSet expands seed paths to all Go files in their directories.
func packageFileSet(paths []string) (map[string]struct{}, error) {
	dirs := make(map[string]struct{})
	for _, path := range paths {
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		abs, err := filepath.Abs(path)
		if err != nil {
			return nil, fmt.Errorf("abs path: %w", err)
		}
		dirs[filepath.Dir(abs)] = struct{}{}
	}
	files := make(map[string]struct{})
	if err := addGoFilesFromDirs(files, dirs); err != nil {
		return nil, err
	}
	return files, nil
}

// addGoFilesFromDirs adds Go source files from each directory to the set.
func addGoFilesFromDirs(files map[string]struct{}, dirs map[string]struct{}) error {
	for dir := range dirs {
		if err := addGoFilesFromDir(files, dir); err != nil {
			return err
		}
	}
	return nil
}

// addGoFilesFromDir adds Go source files from a single directory.
func addGoFilesFromDir(files map[string]struct{}, dir string) error {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return fmt.Errorf("read dir %s: %w", dir, err)
	}
	for _, entry := range entries {
		if entry.IsDir() {
			continue
		}
		if filepath.Ext(entry.Name()) != ".go" {
			continue
		}
		path := filepath.Join(dir, entry.Name())
		files[path] = struct{}{}
	}
	return nil
}

// moduleRoots resolves the module or repo roots for the seed files.
func moduleRoots(paths []string) ([]string, error) {
	roots := make(map[string]struct{})
	for _, path := range paths {
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		root, err := findModuleRoot(path)
		if err != nil {
			return nil, err
		}
		if root != "" {
			roots[root] = struct{}{}
		}
	}
	if len(roots) == 0 {
		return nil, fmt.Errorf("module roots not found for seed paths")
	}
	return sortedPaths(roots), nil
}

// findModuleRoot walks up from a file to locate go.mod, go.work, or .git.
func findModuleRoot(path string) (string, error) {
	if strings.TrimSpace(path) == "" {
		return "", fmt.Errorf("path is empty")
	}
	abs, err := filepath.Abs(path)
	if err != nil {
		return "", fmt.Errorf("abs path: %w", err)
	}
	dir := filepath.Dir(abs)
	for {
		if fileExists(filepath.Join(dir, "go.mod")) || fileExists(filepath.Join(dir, "go.work")) {
			return dir, nil
		}
		if fileExists(filepath.Join(dir, ".git")) {
			return dir, nil
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return "", fmt.Errorf("module root not found for %s", path)
		}
		dir = parent
	}
}

// fileExists reports whether a filesystem path exists.
func fileExists(path string) bool {
	if strings.TrimSpace(path) == "" {
		return false
	}
	_, err := os.Stat(path)
	return err == nil
}

// isUnderRoots reports whether a path is under any of the roots.
func isUnderRoots(path string, roots []string) bool {
	if strings.TrimSpace(path) == "" {
		return false
	}
	clean := filepath.Clean(path)
	moduleRoot, err := findModuleRoot(clean)
	if err != nil {
		return false
	}
	moduleRoot = filepath.Clean(moduleRoot)
	for _, root := range roots {
		root = filepath.Clean(root)
		if moduleRoot == root {
			return true
		}
	}
	return false
}

// sortedPaths returns sorted keys for a path set.
func sortedPaths(values map[string]struct{}) []string {
	keys := make([]string, 0, len(values))
	for key := range values {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	return keys
}
