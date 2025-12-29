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
	if r == nil {
		return fmt.Errorf("runner is nil")
	}
	diff, err := r.diff.Diff(ctx, repoRoot, fromRev, toRev)
	if err != nil {
		return fmt.Errorf("diff revisions: %w", err)
	}
	deleted := deletedGoFiles(repoRoot, diff)
	if err := r.service.DeleteFiles(ctx, req.RepoRef, deleted); err != nil {
		return err
	}
	req.FilePaths = changedGoFiles(repoRoot, diff)
	if err := r.service.Ingest(ctx, req); err != nil {
		return err
	}
	return nil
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
