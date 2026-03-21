// Package cli wires CLI commands to application services.
package cli

import (
	"errors"
	"os"
	"strings"
	"sync"
	"time"
)

// fileLogBuffer tails one persisted log file on demand for log-pane rendering.
type fileLogBuffer struct {
	mu          sync.Mutex
	paths       []string
	maxBytes    int64
	cached      string
	changed     bool
	loaded      bool
	lastPath    string
	lastSize    int64
	lastModTime time.Time
}

// newFileLogBuffer allocates one file-backed log buffer for the provided path candidates.
func newFileLogBuffer(maxBytes int64, paths ...string) *fileLogBuffer {
	filtered := make([]string, 0, len(paths))
	for _, path := range paths {
		path = strings.TrimSpace(path)
		if path == "" {
			continue
		}
		filtered = append(filtered, path)
	}
	return &fileLogBuffer{
		paths:    filtered,
		maxBytes: maxBytes,
	}
}

// String returns the current tailed log content.
func (b *fileLogBuffer) String() string {
	if b == nil {
		return ""
	}
	b.mu.Lock()
	defer b.mu.Unlock()

	b.refreshLocked()
	return b.cached
}

// ConsumeChanged reports whether the tailed file changed since the last check.
func (b *fileLogBuffer) ConsumeChanged() bool {
	if b == nil {
		return false
	}
	b.mu.Lock()
	defer b.mu.Unlock()

	b.refreshLocked()
	changed := b.changed
	b.changed = false
	return changed
}

// refreshLocked reloads the cached tail when the target file changes.
func (b *fileLogBuffer) refreshLocked() {
	if b == nil {
		return
	}
	resolved, info, err := b.activeFileSnapshotLocked()
	switch {
	case errors.Is(err, os.ErrNotExist):
		if b.loaded && b.cached != "" {
			b.cached = ""
			b.changed = true
		}
		b.loaded = true
		b.lastPath = ""
		b.lastSize = 0
		b.lastModTime = time.Time{}
		return
	case err != nil:
		return
	}
	if b.loaded && resolved == b.lastPath && info.Size() == b.lastSize && info.ModTime().Equal(b.lastModTime) {
		return
	}
	payload, err := readFileTail(resolved, b.maxBytes)
	if err != nil {
		return
	}
	next := string(payload)
	if !b.loaded || next != b.cached {
		b.cached = next
		b.changed = true
	}
	b.loaded = true
	b.lastPath = resolved
	b.lastSize = info.Size()
	b.lastModTime = info.ModTime()
}

// activeFileSnapshotLocked chooses the highest-priority existing log file path.
func (b *fileLogBuffer) activeFileSnapshotLocked() (string, os.FileInfo, error) {
	if b == nil || len(b.paths) == 0 {
		return "", nil, os.ErrNotExist
	}
	var lastResolutionErr error
	for _, path := range b.paths {
		resolved, err := resolveLogFilePath(path)
		if err != nil {
			lastResolutionErr = err
			continue
		}
		info, err := os.Stat(resolved)
		if err == nil {
			return resolved, info, nil
		}
		if !errors.Is(err, os.ErrNotExist) {
			return "", nil, err
		}
	}
	if lastResolutionErr != nil {
		return "", nil, lastResolutionErr
	}
	return "", nil, os.ErrNotExist
}
