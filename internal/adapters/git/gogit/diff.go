// Package gogit provides a go-git adapter for repository diff operations.
package gogit

import (
	"context"
	"fmt"
	"path/filepath"
	"strings"

	"github.com/go-git/go-git/v5"
	"github.com/go-git/go-git/v5/plumbing"
	"github.com/go-git/go-git/v5/plumbing/object"
	"github.com/go-git/go-git/v5/utils/merkletrie"

	"github.com/evanmschultz/hylla/internal/core"
)

// Client implements Git diff operations using go-git.
type Client struct{}

// New constructs a go-git diff client.
func New() *Client {
	return &Client{}
}

// Diff computes file-level changes between two revisions with rename/copy detection.
func (c *Client) Diff(ctx context.Context, repoRoot, fromRev, toRev string) (core.Diff, error) {
	if strings.TrimSpace(repoRoot) == "" {
		return core.Diff{}, fmt.Errorf("repo root is empty")
	}
	if strings.TrimSpace(fromRev) == "" {
		return core.Diff{}, fmt.Errorf("from revision is empty")
	}
	if strings.TrimSpace(toRev) == "" {
		return core.Diff{}, fmt.Errorf("to revision is empty")
	}
	if err := ctx.Err(); err != nil {
		return core.Diff{}, err
	}

	repo, err := git.PlainOpen(repoRoot)
	if err != nil {
		return core.Diff{}, fmt.Errorf("open repo: %w", err)
	}

	fromHash, err := resolveRevision(repo, fromRev)
	if err != nil {
		return core.Diff{}, err
	}
	toHash, err := resolveRevision(repo, toRev)
	if err != nil {
		return core.Diff{}, err
	}

	fromTree, err := commitTree(repo, fromHash)
	if err != nil {
		return core.Diff{}, err
	}
	toTree, err := commitTree(repo, toHash)
	if err != nil {
		return core.Diff{}, err
	}

	changes, err := fromTree.Diff(toTree)
	if err != nil {
		return core.Diff{}, fmt.Errorf("diff trees: %w", err)
	}

	fromHashes, err := treeHashIndex(fromTree)
	if err != nil {
		return core.Diff{}, err
	}

	var inserts []hashPath
	var deletes []hashPath
	results := make([]core.DiffChange, 0)

	for _, change := range changes {
		if err := ctx.Err(); err != nil {
			return core.Diff{}, err
		}
		action, err := change.Action()
		if err != nil {
			return core.Diff{}, fmt.Errorf("change action: %w", err)
		}
		switch action {
		case merkletrie.Insert:
			if entry, ok := entryHash(change.To); ok {
				inserts = append(inserts, hashPath{path: change.To.Name, hash: entry})
			}
		case merkletrie.Delete:
			if entry, ok := entryHash(change.From); ok {
				deletes = append(deletes, hashPath{path: change.From.Name, hash: entry})
			}
		case merkletrie.Modify:
			if change.From.Name != "" && change.To.Name != "" && change.From.Name != change.To.Name {
				contentChanged := true
				if fromHash, ok := entryHash(change.From); ok {
					if toHash, ok := entryHash(change.To); ok && fromHash == toHash {
						contentChanged = false
					}
				}
				results = append(results, core.DiffChange{
					Path:           change.To.Name,
					OldPath:        change.From.Name,
					Kind:           core.DiffChangeRename,
					ContentChanged: contentChanged,
				})
				continue
			}
			path := changePath(change)
			if path != "" {
				results = append(results, core.DiffChange{
					Path:           path,
					Kind:           core.DiffChangeModify,
					ContentChanged: true,
				})
			}
		default:
			return core.Diff{}, fmt.Errorf("unsupported change action: %v", action)
		}
	}

	deleteMap := hashPathsByHash(deletes)
	for _, insert := range inserts {
		if paths := deleteMap[insert.hash]; len(paths) > 0 {
			oldPath := paths[0]
			deleteMap[insert.hash] = paths[1:]
			results = append(results, core.DiffChange{
				Path:           insert.path,
				OldPath:        oldPath,
				Kind:           core.DiffChangeRename,
				ContentChanged: false,
			})
			continue
		}
		if sources := fromHashes[insert.hash]; len(sources) > 0 {
			results = append(results, core.DiffChange{
				Path:           insert.path,
				OldPath:        sources[0],
				Kind:           core.DiffChangeCopy,
				ContentChanged: true,
			})
			continue
		}
		results = append(results, core.DiffChange{
			Path:           insert.path,
			Kind:           core.DiffChangeAdd,
			ContentChanged: true,
		})
	}

	for hash, paths := range deleteMap {
		_ = hash
		for _, path := range paths {
			results = append(results, core.DiffChange{
				Path:           path,
				Kind:           core.DiffChangeDelete,
				ContentChanged: false,
			})
		}
	}

	return core.Diff{Changes: normalizePaths(results)}, nil
}

// hashPath tracks a path and its blob hash for rename/copy detection.
type hashPath struct {
	path string
	hash plumbing.Hash
}

// resolveRevision resolves a revision string to a commit hash.
func resolveRevision(repo *git.Repository, rev string) (plumbing.Hash, error) {
	hash, err := repo.ResolveRevision(plumbing.Revision(rev))
	if err != nil {
		return plumbing.ZeroHash, fmt.Errorf("resolve revision %q: %w", rev, err)
	}
	return *hash, nil
}

// commitTree loads the tree for a commit hash.
func commitTree(repo *git.Repository, hash plumbing.Hash) (*object.Tree, error) {
	commit, err := repo.CommitObject(hash)
	if err != nil {
		return nil, fmt.Errorf("commit %s: %w", hash.String(), err)
	}
	tree, err := commit.Tree()
	if err != nil {
		return nil, fmt.Errorf("commit tree %s: %w", hash.String(), err)
	}
	return tree, nil
}

// entryHash returns a blob hash for a change entry when it is a file.
func entryHash(entry object.ChangeEntry) (plumbing.Hash, bool) {
	if entry.Tree == nil {
		return plumbing.ZeroHash, false
	}
	if !entry.TreeEntry.Mode.IsFile() {
		return plumbing.ZeroHash, false
	}
	return entry.TreeEntry.Hash, true
}

// treeHashIndex builds a map of blob hashes to file paths.
func treeHashIndex(tree *object.Tree) (map[plumbing.Hash][]string, error) {
	if tree == nil {
		return map[plumbing.Hash][]string{}, nil
	}
	index := make(map[plumbing.Hash][]string)
	if err := tree.Files().ForEach(func(file *object.File) error {
		index[file.Hash] = append(index[file.Hash], file.Name)
		return nil
	}); err != nil {
		return index, fmt.Errorf("walk tree files: %w", err)
	}
	return index, nil
}

// hashPathsByHash groups paths by hash.
func hashPathsByHash(paths []hashPath) map[plumbing.Hash][]string {
	grouped := make(map[plumbing.Hash][]string)
	for _, entry := range paths {
		grouped[entry.hash] = append(grouped[entry.hash], entry.path)
	}
	return grouped
}

// changePath chooses the most relevant path for a change.
func changePath(change *object.Change) string {
	if change.To.Name != "" {
		return change.To.Name
	}
	return change.From.Name
}

// normalizePaths converts diff paths to slash form.
func normalizePaths(changes []core.DiffChange) []core.DiffChange {
	for i := range changes {
		changes[i].Path = filepath.ToSlash(changes[i].Path)
		changes[i].OldPath = filepath.ToSlash(changes[i].OldPath)
	}
	return changes
}
