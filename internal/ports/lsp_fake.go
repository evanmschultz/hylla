// Package ports declares the rebuild's language-agnostic port interfaces.
// See types.go for the DTO types used by these interfaces.
package ports

import "context"

// FakeLSP is a configurable test double for LSPPort. It is safe to use in
// package ports (not ports_test) so that service-layer test packages can
// import it directly without a circular dependency. Tests set per-method result
// fields before calling the corresponding method; the fake returns them verbatim.
//
// Zero-value behaviour: if a result field is not set and the corresponding error
// field is nil, the method returns the Go zero value for its result type. This
// is explicit and expected — callers that require a non-zero result must set the
// appropriate field before the call. No silent coercion occurs.
type FakeLSP struct {
	// DefinitionResult is the Definition value returned by Definition().
	DefinitionResult Definition

	// DefinitionErr is the error returned by Definition().
	DefinitionErr error

	// PackageInfoResult is the PackageInfo value returned by PackageInfo().
	PackageInfoResult PackageInfo

	// PackageInfoErr is the error returned by PackageInfo().
	PackageInfoErr error

	// ReferencesResult is the []Reference slice returned by References().
	// Nil means no references found (empty success); set to a non-nil slice to
	// return specific reference values.
	ReferencesResult []Reference

	// ReferencesErr is the error returned by References().
	ReferencesErr error

	// DocResult is the documentation string returned by Doc().
	DocResult string

	// DocErr is the error returned by Doc().
	DocErr error
}

// Definition implements LSPPort. It ignores ctx, fileURI, and pos and returns
// the configured DefinitionResult and DefinitionErr fields. Parameters are
// named _ to document that they are intentionally unused in this test double.
func (f *FakeLSP) Definition(_ context.Context, _ string, _ Position) (Definition, error) {
	return f.DefinitionResult, f.DefinitionErr
}

// PackageInfo implements LSPPort. It ignores ctx and fileURI and returns the
// configured PackageInfoResult and PackageInfoErr fields. Parameters are named _
// to document that they are intentionally unused in this test double.
func (f *FakeLSP) PackageInfo(_ context.Context, _ string) (PackageInfo, error) {
	return f.PackageInfoResult, f.PackageInfoErr
}

// References implements LSPPort. It ignores ctx, fileURI, and pos and returns
// the configured ReferencesResult and ReferencesErr fields. Parameters are named
// _ to document that they are intentionally unused in this test double.
func (f *FakeLSP) References(_ context.Context, _ string, _ Position) ([]Reference, error) {
	return f.ReferencesResult, f.ReferencesErr
}

// Doc implements LSPPort. It ignores ctx, fileURI, and pos and returns the
// configured DocResult and DocErr fields. Parameters are named _ to document
// that they are intentionally unused in this test double.
func (f *FakeLSP) Doc(_ context.Context, _ string, _ Position) (string, error) {
	return f.DocResult, f.DocErr
}
