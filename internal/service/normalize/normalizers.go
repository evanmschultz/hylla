package normalize

import "strings"

// NormalizeNodeType maps a caller-supplied node type to its canonical lower-case
// form, falling back to the provided default when the input is empty or
// whitespace-only. The function does not validate against any enumerated set of
// allowed values; callers that need strict validation should call a dedicated
// validator after normalisation.
//
// This is a byte-for-byte semantic port of normalizeNodeType in
// internal/cli/mcp_tools.go; symbol visibility is the only change.
func NormalizeNodeType(value string, fallback string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	if value == "" {
		return fallback
	}
	return value
}

// NormalizeEmbeddingField validates and canonicalises a vector embedding field
// name. It returns the lower-cased, trimmed value when it is one of the three
// recognised fields ("summary", "content", "docstring"), and returns an empty
// string for any other input — including empty and whitespace-only strings.
// Callers that need a fallback default should check the returned string for
// emptiness and substitute their preferred default.
//
// This is a byte-for-byte semantic port of normalizeEmbeddingField in
// internal/cli/mcp_tools.go; symbol visibility is the only change.
func NormalizeEmbeddingField(value string) string {
	value = strings.ToLower(strings.TrimSpace(value))
	switch value {
	case "summary", "content", "docstring":
		return value
	default:
		return ""
	}
}

// ContainsString reports whether target is present in values using exact string
// equality. It performs a linear scan and returns false immediately for nil or
// empty slices.
//
// This is a byte-for-byte semantic port of containsString in
// internal/cli/mcp_tools.go; symbol visibility is the only change.
func ContainsString(values []string, target string) bool {
	for _, value := range values {
		if value == target {
			return true
		}
	}
	return false
}
