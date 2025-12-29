// Package core holds language-agnostic domain types shared across services.
package core

// DiffChangeKind identifies how a file changed between commits.
type DiffChangeKind string

const (
	// DiffChangeAdd indicates a new file was added.
	DiffChangeAdd DiffChangeKind = "add"
	// DiffChangeModify indicates an existing file was modified.
	DiffChangeModify DiffChangeKind = "modify"
	// DiffChangeDelete indicates a file was removed.
	DiffChangeDelete DiffChangeKind = "delete"
	// DiffChangeRename indicates a file was renamed.
	DiffChangeRename DiffChangeKind = "rename"
	// DiffChangeCopy indicates a file was copied.
	DiffChangeCopy DiffChangeKind = "copy"
)

// DiffChange represents a single file-level change.
type DiffChange struct {
	Path           string
	OldPath        string
	Kind           DiffChangeKind
	ContentChanged bool // ContentChanged reports whether file contents differ between revisions.
}

// Diff captures the file changes needed to plan an ingest run.
type Diff struct {
	Changes []DiffChange
}
