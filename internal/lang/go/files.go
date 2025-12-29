// Package golang provides Go-specific DTOs for language adapters.
package golang

import (
	"path/filepath"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/evanmschultz/hylla/internal/core"
)

// IsTestFile reports whether a path represents a Go test source file.
func IsTestFile(path string) bool {
	if path == "" {
		return false
	}
	return strings.HasSuffix(path, "_test.go")
}

// IsTestPackage reports whether a package name is a Go test package.
func IsTestPackage(name string) bool {
	if name == "" {
		return false
	}
	return strings.HasSuffix(name, "_test")
}

// IsTestEntrypoint reports whether a function name is a Go test entrypoint.
func IsTestEntrypoint(name string) bool {
	return isTestName(name, "Test") ||
		isTestName(name, "Benchmark") ||
		isTestName(name, "Fuzz") ||
		isTestName(name, "Example")
}

// VisibilityForName derives API visibility from a Go identifier.
func VisibilityForName(name string) core.Visibility {
	if isExportedName(name) {
		return core.VisibilityPublic
	}
	return core.VisibilityPrivate
}

// IsInternalImport reports whether an import path is under an internal directory.
func IsInternalImport(importPath string) bool {
	if importPath == "" {
		return false
	}
	normalized := filepath.ToSlash(importPath)
	for _, segment := range strings.Split(normalized, "/") {
		if segment == "internal" {
			return true
		}
	}
	return false
}

// isTestName reports whether name starts with prefix and is a valid test identifier.
func isTestName(name, prefix string) bool {
	if !strings.HasPrefix(name, prefix) {
		return false
	}
	if len(name) == len(prefix) {
		return false
	}
	r, _ := utf8FirstRune(name[len(prefix):])
	return !unicode.IsLower(r)
}

// isExportedName reports whether the name begins with an upper-case rune.
func isExportedName(name string) bool {
	if name == "" {
		return false
	}
	r, _ := utf8FirstRune(name)
	return unicode.IsUpper(r)
}

// utf8FirstRune returns the first rune in the string.
func utf8FirstRune(text string) (rune, int) {
	return utf8.DecodeRuneInString(text)
}
