// Package cli wires CLI commands to application services.
package cli

import "strings"

// stringSliceValue collects repeated string flags into a slice.
type stringSliceValue struct {
	values *[]string
}

// newStringSliceValue returns a flag.Value for collecting string slices.
func newStringSliceValue(target *[]string) *stringSliceValue {
	return &stringSliceValue{values: target}
}

// String returns the current slice as a comma-separated string.
func (s *stringSliceValue) String() string {
	if s == nil || s.values == nil || len(*s.values) == 0 {
		return ""
	}
	return strings.Join(*s.values, ",")
}

// Set appends a new value to the slice.
func (s *stringSliceValue) Set(value string) error {
	if s == nil || s.values == nil {
		return nil
	}
	value = strings.TrimSpace(value)
	if value == "" {
		return nil
	}
	*s.values = append(*s.values, value)
	return nil
}
