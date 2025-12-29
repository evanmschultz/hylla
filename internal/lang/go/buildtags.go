// Package golang provides Go-specific DTOs for language adapters.
package golang

import (
	"bufio"
	"bytes"
	"go/build/constraint"
	"path/filepath"
	"sort"
	"strings"

	"github.com/evanmschultz/hylla/internal/core"
)

// BuildLabelsFromSource extracts build labels from a Go source file.
func BuildLabelsFromSource(path string, src []byte) core.BuildLabels {
	exprs := buildConstraintExprs(src)
	if len(exprs) == 0 {
		return buildLabelsFromFilename(path)
	}
	tags := make(map[string]struct{})
	negated := make(map[string]struct{})
	for _, expr := range exprs {
		collectTags(expr, false, tags, negated)
	}
	labels := buildLabelsFromFilename(path)
	for tag := range tags {
		switch {
		case isGoosTag(tag):
			labels.Goos = append(labels.Goos, tag)
		case isGoarchTag(tag):
			labels.Goarch = append(labels.Goarch, tag)
		default:
			labels.Tags = append(labels.Tags, tag)
		}
	}
	for tag := range negated {
		labels.Tags = append(labels.Tags, "!"+tag)
	}
	sort.Strings(labels.Goos)
	sort.Strings(labels.Goarch)
	sort.Strings(labels.Tags)
	return labels
}

// buildConstraintExprs gathers build constraint expressions from the file header.
func buildConstraintExprs(src []byte) []constraint.Expr {
	scanner := bufio.NewScanner(bytes.NewReader(src))
	exprs := make([]constraint.Expr, 0)
	inBlock := false
	for scanner.Scan() {
		line := scanner.Text()
		trimmed := strings.TrimSpace(line)
		if trimmed == "" {
			continue
		}
		if inBlock {
			if strings.Contains(trimmed, "*/") {
				inBlock = false
			}
			continue
		}
		if strings.HasPrefix(trimmed, "/*") {
			if !strings.Contains(trimmed, "*/") {
				inBlock = true
			}
			continue
		}
		if strings.HasPrefix(trimmed, "//") {
			if expr, err := constraint.Parse(trimmed); err == nil {
				exprs = append(exprs, expr)
			}
			continue
		}
		if strings.HasPrefix(trimmed, "package ") {
			return exprs
		}
		break
	}
	return exprs
}

// collectTags adds all tag identifiers referenced by a build expression.
func collectTags(expr constraint.Expr, negate bool, tags, negated map[string]struct{}) {
	switch node := expr.(type) {
	case *constraint.TagExpr:
		if node.Tag != "" {
			if negate {
				negated[node.Tag] = struct{}{}
			} else {
				tags[node.Tag] = struct{}{}
			}
		}
	case *constraint.NotExpr:
		collectTags(node.X, !negate, tags, negated)
	case *constraint.AndExpr:
		collectTags(node.X, negate, tags, negated)
		collectTags(node.Y, negate, tags, negated)
	case *constraint.OrExpr:
		collectTags(node.X, negate, tags, negated)
		collectTags(node.Y, negate, tags, negated)
	}
}

// buildLabelsFromFilename extracts GOOS/GOARCH labels from the file name.
func buildLabelsFromFilename(path string) core.BuildLabels {
	base := filepath.Base(path)
	if !strings.HasSuffix(base, ".go") {
		return core.BuildLabels{}
	}
	name := strings.TrimSuffix(base, ".go")
	name = strings.TrimSuffix(name, "_test")
	parts := strings.Split(name, "_")
	if len(parts) == 0 {
		return core.BuildLabels{}
	}
	labels := core.BuildLabels{}
	last := parts[len(parts)-1]
	if isGoosTag(last) {
		labels.Goos = append(labels.Goos, last)
	} else if isGoarchTag(last) {
		labels.Goarch = append(labels.Goarch, last)
	}
	if len(parts) >= 2 {
		prev := parts[len(parts)-2]
		if isGoosTag(prev) && isGoarchTag(last) {
			labels.Goos = append(labels.Goos, prev)
		}
	}
	return labels
}

// isGoosTag reports whether the tag is a recognized GOOS value.
func isGoosTag(tag string) bool {
	_, ok := goosTags[tag]
	return ok
}

// isGoarchTag reports whether the tag is a recognized GOARCH value.
func isGoarchTag(tag string) bool {
	_, ok := goarchTags[tag]
	return ok
}

// goosTags lists the GOOS values reported by `go tool dist list`.
var goosTags = map[string]struct{}{
	"aix":       {},
	"android":   {},
	"darwin":    {},
	"dragonfly": {},
	"freebsd":   {},
	"illumos":   {},
	"ios":       {},
	"js":        {},
	"linux":     {},
	"netbsd":    {},
	"openbsd":   {},
	"plan9":     {},
	"solaris":   {},
	"wasip1":    {},
	"windows":   {},
}

// goarchTags lists the GOARCH values reported by `go tool dist list`.
var goarchTags = map[string]struct{}{
	"386":      {},
	"amd64":    {},
	"arm":      {},
	"arm64":    {},
	"loong64":  {},
	"mips":     {},
	"mips64":   {},
	"mips64le": {},
	"mipsle":   {},
	"ppc64":    {},
	"ppc64le":  {},
	"riscv64":  {},
	"s390x":    {},
	"wasm":     {},
}
