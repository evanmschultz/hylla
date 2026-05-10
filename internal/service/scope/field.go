// Package scope provides shared scope-resolution helpers, traversal-scope
// constants, and DQL filter primitives extracted from internal/cli for use by
// the typed service-layer packages under internal/service/.
//
// The package is intentionally a small utility surface — pure functions and
// constants over plain types (map[string]any, string, core.ArtifactRef). It
// has no Service struct, no constructor, and no DI surface; callers compose
// the helpers directly. Behavior is byte-for-byte identical to the lowercase
// originals in internal/cli/{mcp_nav.go, mcp_tools.go, mcp_queries.go,
// mcp_refs.go}, which remain in place during the Phase 1a additive
// extraction and are deleted in a later Phase 2 sub-drop.
package scope

import (
	"fmt"
	"strings"
)

// StringField extracts a string field from a JSON-decoded map[string]any and
// returns its trimmed value. Missing keys, nil maps, and empty strings yield
// "". Non-string typed values are formatted via fmt.Sprint and trimmed,
// matching the lossy-but-permissive behavior of the lowercase original
// stringField helper in internal/cli/mcp_nav.go.
func StringField(node map[string]any, key string) string {
	value, ok := node[key]
	if !ok {
		return ""
	}
	switch typed := value.(type) {
	case string:
		return strings.TrimSpace(typed)
	default:
		return strings.TrimSpace(fmt.Sprint(typed))
	}
}

// BoolField extracts a boolean field from a JSON-decoded map[string]any.
// Missing keys and nil maps yield false. Bool-typed values pass through
// directly. String values are matched case-insensitively against "true" after
// trimming. Other typed values are formatted via fmt.Sprint and re-tested
// case-insensitively, preserving the lossy-but-permissive behavior of the
// lowercase original boolField helper in internal/cli/mcp_nav.go (e.g.
// json.Number("1") yields false, but a custom Stringer that prints "true"
// would yield true).
func BoolField(node map[string]any, key string) bool {
	value, ok := node[key]
	if !ok {
		return false
	}
	switch typed := value.(type) {
	case bool:
		return typed
	case string:
		return strings.EqualFold(strings.TrimSpace(typed), "true")
	default:
		return strings.EqualFold(strings.TrimSpace(fmt.Sprint(typed)), "true")
	}
}
