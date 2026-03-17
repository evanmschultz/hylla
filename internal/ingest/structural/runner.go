// Package structural orchestrates structural ingest for code.
package structural

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
	"github.com/evanmschultz/hylla/internal/ports"
)

// Runner coordinates diff planning and structural ingest.
type Runner struct {
	diff    ports.GitDiffPort
	service *Service
}

// NewRunner builds a runner with the required ports and services.
func NewRunner(diff ports.GitDiffPort, service *Service) (*Runner, error) {
	if diff == nil {
		return nil, fmt.Errorf("git diff port is nil")
	}
	if service == nil {
		return nil, fmt.Errorf("service is nil")
	}
	return &Runner{diff: diff, service: service}, nil
}

// IngestRange computes the diff and ingests the changed Go files.
func (r *Runner) IngestRange(ctx context.Context, repoRoot, fromRev, toRev string, req Request) error {
	_, err := r.IngestRangeWithBatch(ctx, repoRoot, fromRev, toRev, req)
	return err
}

// IngestRangeWithBatch computes the diff and ingests the changed Go files.
func (r *Runner) IngestRangeWithBatch(ctx context.Context, repoRoot, fromRev, toRev string, req Request) (core.StructuralBatch, error) {
	if r == nil {
		return core.StructuralBatch{}, fmt.Errorf("runner is nil")
	}
	diff, err := r.diff.Diff(ctx, repoRoot, fromRev, toRev)
	if err != nil {
		return core.StructuralBatch{}, fmt.Errorf("diff revisions: %w", err)
	}
	deleted := deletedGoFiles(repoRoot, diff)
	definitionClosed := definitionClosedGoFiles(repoRoot, diff)
	if err := r.service.DeleteFiles(ctx, req.ArtifactRef, deleted, definitionClosed, req.Version.Start, req.Commit); err != nil {
		return core.StructuralBatch{}, err
	}
	req.FilePaths = changedGoFiles(repoRoot, diff)
	req.DefinitionPaths = definitionChangedGoFiles(repoRoot, diff)
	batch, err := r.service.IngestWithBatch(ctx, req)
	if err != nil {
		return core.StructuralBatch{}, err
	}
	return batch, nil
}

// changedGoFiles filters diff changes to a unique list of Go source files.
func changedGoFiles(repoRoot string, diff core.Diff) []string {
	paths := make(map[string]struct{})
	for _, change := range diff.Changes {
		if change.Kind == core.DiffChangeDelete {
			continue
		}
		path := strings.TrimSpace(change.Path)
		if path == "" {
			continue
		}
		if filepath.Ext(path) != ".go" {
			continue
		}
		paths[filepath.Join(repoRoot, path)] = struct{}{}
	}

	files := make([]string, 0, len(paths))
	for path := range paths {
		files = append(files, path)
	}
	return files
}

// deletedGoFiles filters diff changes to a unique list of deleted Go files.
func deletedGoFiles(repoRoot string, diff core.Diff) []string {
	paths := make(map[string]struct{})
	for _, change := range diff.Changes {
		if change.Kind != core.DiffChangeDelete && change.Kind != core.DiffChangeRename {
			continue
		}
		path := change.Path
		if change.Kind == core.DiffChangeRename && strings.TrimSpace(change.OldPath) != "" {
			path = change.OldPath
		}
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		if filepath.Ext(path) != ".go" {
			continue
		}
		paths[filepath.Join(repoRoot, path)] = struct{}{}
	}

	files := make([]string, 0, len(paths))
	for path := range paths {
		files = append(files, path)
	}
	return files
}

// definitionClosedGoFiles returns Go files whose definitions should be closed due to deletion.
func definitionClosedGoFiles(repoRoot string, diff core.Diff) []string {
	paths := make(map[string]struct{})
	for _, change := range diff.Changes {
		switch change.Kind {
		case core.DiffChangeDelete:
		case core.DiffChangeRename:
			if !change.ContentChanged {
				oldKey := packageKeyForPath(repoRoot, change.OldPath)
				newKey := packageKeyForPath(repoRoot, change.Path)
				if oldKey == "" || newKey == "" || oldKey == newKey {
					continue
				}
			}
		default:
			continue
		}
		path := change.Path
		if change.Kind == core.DiffChangeRename && strings.TrimSpace(change.OldPath) != "" {
			path = change.OldPath
		}
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		if filepath.Ext(path) != ".go" {
			continue
		}
		paths[filepath.Join(repoRoot, path)] = struct{}{}
	}

	files := make([]string, 0, len(paths))
	for path := range paths {
		files = append(files, path)
	}
	return files
}

// packageKeyForPath returns a best-effort import path key for a file path.
func packageKeyForPath(repoRoot, path string) string {
	path = strings.TrimSpace(path)
	if path == "" {
		return ""
	}
	abs := path
	if !filepath.IsAbs(abs) {
		abs = filepath.Join(repoRoot, abs)
	}
	abs = filepath.Clean(abs)
	dir := filepath.Dir(abs)
	root, err := findModuleRoot(abs)
	if err == nil && root != "" {
		modulePath := ""
		goModPath := filepath.Join(root, "go.mod")
		if fileExists(goModPath) {
			if parsedModule, _, _, parseErr := parseGoMod(goModPath); parseErr == nil {
				modulePath = strings.TrimSpace(parsedModule)
			}
		}
		if rel, relErr := filepath.Rel(root, dir); relErr == nil {
			rel = filepath.ToSlash(rel)
			if rel == "." {
				if modulePath != "" {
					return modulePath
				}
				return filepath.ToSlash(root)
			}
			if modulePath != "" {
				return filepath.ToSlash(filepath.Join(modulePath, rel))
			}
			return rel
		}
	}
	if rel, relErr := filepath.Rel(repoRoot, dir); relErr == nil {
		rel = filepath.ToSlash(rel)
		if rel == "." {
			return filepath.ToSlash(repoRoot)
		}
		return rel
	}
	return filepath.ToSlash(dir)
}

// definitionChangedGoFiles returns Go files whose contents changed.
func definitionChangedGoFiles(repoRoot string, diff core.Diff) []string {
	paths := make(map[string]struct{})
	for _, change := range diff.Changes {
		switch change.Kind {
		case core.DiffChangeAdd, core.DiffChangeModify, core.DiffChangeCopy:
		case core.DiffChangeRename:
			if !change.ContentChanged {
				continue
			}
		default:
			continue
		}
		path := strings.TrimSpace(change.Path)
		if path == "" {
			continue
		}
		if filepath.Ext(path) != ".go" {
			continue
		}
		paths[filepath.Join(repoRoot, path)] = struct{}{}
	}

	files := make([]string, 0, len(paths))
	for path := range paths {
		files = append(files, path)
	}
	return files
}
