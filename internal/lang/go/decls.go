// Package golang provides Go-specific DTOs for language adapters.
package golang

// RangeContains reports whether the position is within the range.
func RangeContains(r Range, pos Position) bool {
	if pos.Line < r.Start.Line || pos.Line > r.End.Line {
		return false
	}
	if pos.Line == r.Start.Line && pos.Column < r.Start.Column {
		return false
	}
	if pos.Line == r.End.Line && pos.Column > r.End.Column {
		return false
	}
	return true
}

// FindDeclAt returns the declaration in a file covering the position.
func FindDeclAt(files []File, uri string, pos Position) (Decl, bool) {
	for _, file := range files {
		if file.URI != uri {
			continue
		}
		for _, decl := range file.Decls {
			if RangeContains(decl.SpanRange, pos) {
				return decl, true
			}
		}
	}
	return Decl{}, false
}
