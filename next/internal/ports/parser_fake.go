// Package ports declares the rebuild's language-agnostic port interfaces.
// See types.go for the DTO types used by these interfaces.
package ports

import "context"

// FakeParser is a configurable test double for ParserPort. It is safe to use
// in package ports (not ports_test) so that service-layer test packages can
// import it directly without a circular dependency. Tests set Files and/or Err
// before calling ParseFiles; the fake returns them verbatim.
//
// Zero-value behaviour: if neither Files nor Err is set, ParseFiles returns
// (nil, nil) — an empty success. This is explicit and expected; callers that
// require a non-empty result must set Files before the call.
type FakeParser struct {
	// Files is the slice of ParsedFile values that ParseFiles will return on
	// the next call. Set this before calling ParseFiles to control the result.
	Files []ParsedFile

	// Err is the error that ParseFiles will return on the next call. Set this
	// to simulate a parse failure. If Err is non-nil, Files is still returned
	// alongside it (callers that check the error first may ignore Files).
	Err error
}

// ParseFiles implements ParserPort. It ignores ctx and paths and returns the
// configured Files and Err fields. The parameter _ documents that ctx is
// intentionally unused in this test double.
func (f *FakeParser) ParseFiles(_ context.Context, _ []string) ([]ParsedFile, error) {
	return f.Files, f.Err
}
