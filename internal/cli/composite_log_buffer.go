// Package cli wires CLI commands to application services.
package cli

import "strings"

// compositeLogBuffer merges multiple log sources into one de-duplicated snapshot.
type compositeLogBuffer struct {
	sources []logSource
}

// Keep the composite log buffer wired to the logSource contract even when no current
// runtime surface needs multi-source composition.
var (
	_ logSource = (*compositeLogBuffer)(nil)
	_           = newCompositeLogBuffer
)

// newCompositeLogBuffer allocates one composite log source from the provided inputs.
func newCompositeLogBuffer(sources ...logSource) *compositeLogBuffer {
	filtered := make([]logSource, 0, len(sources))
	for _, source := range sources {
		if source == nil {
			continue
		}
		filtered = append(filtered, source)
	}
	return &compositeLogBuffer{sources: filtered}
}

// String returns the merged log snapshot across all configured sources.
func (b *compositeLogBuffer) String() string {
	if b == nil {
		return ""
	}
	merged := ""
	for _, source := range b.sources {
		if source == nil {
			continue
		}
		merged = mergeLogSnapshots(merged, source.String())
	}
	return merged
}

// ConsumeChanged reports whether any underlying source changed since the last check.
func (b *compositeLogBuffer) ConsumeChanged() bool {
	if b == nil {
		return false
	}
	changed := false
	for _, source := range b.sources {
		if source == nil {
			continue
		}
		if source.ConsumeChanged() {
			changed = true
		}
	}
	return changed
}

// mergeLogSnapshots appends overlay lines that are not already present as a suffix of base.
func mergeLogSnapshots(base string, overlay string) string {
	base = normalizeLogSnapshot(base)
	overlay = normalizeLogSnapshot(overlay)
	switch {
	case base == "":
		return overlay
	case overlay == "":
		return base
	}
	baseLines := splitLogSnapshotLines(base)
	overlayLines := splitLogSnapshotLines(overlay)
	if len(baseLines) == 0 {
		return overlay
	}
	if len(overlayLines) == 0 {
		return base
	}
	if containsStringSliceSequence(baseLines, overlayLines) {
		return base
	}
	maxOverlap := min(len(baseLines), len(overlayLines))
	overlap := 0
	for size := maxOverlap; size > 0; size-- {
		if equalStringSlices(baseLines[len(baseLines)-size:], overlayLines[:size]) {
			overlap = size
			break
		}
	}
	merged := append(append([]string{}, baseLines...), overlayLines[overlap:]...)
	result := strings.Join(merged, "\n")
	if strings.HasSuffix(base, "\n") || strings.HasSuffix(overlay, "\n") {
		result += "\n"
	}
	return result
}

// normalizeLogSnapshot standardizes newlines before merging snapshots.
func normalizeLogSnapshot(content string) string {
	content = strings.ReplaceAll(content, "\r\n", "\n")
	return strings.ReplaceAll(content, "\r", "\n")
}

// splitLogSnapshotLines splits one normalized snapshot into logical lines.
func splitLogSnapshotLines(content string) []string {
	if content == "" {
		return nil
	}
	content = strings.TrimSuffix(content, "\n")
	if content == "" {
		return nil
	}
	return strings.Split(content, "\n")
}

// equalStringSlices reports whether two string slices contain identical elements.
func equalStringSlices(left []string, right []string) bool {
	if len(left) != len(right) {
		return false
	}
	for index := range left {
		if left[index] != right[index] {
			return false
		}
	}
	return true
}

// containsStringSliceSequence reports whether needle exists contiguously inside haystack.
func containsStringSliceSequence(haystack []string, needle []string) bool {
	if len(needle) == 0 {
		return true
	}
	if len(needle) > len(haystack) {
		return false
	}
	limit := len(haystack) - len(needle)
	for start := 0; start <= limit; start++ {
		if equalStringSlices(haystack[start:start+len(needle)], needle) {
			return true
		}
	}
	return false
}
