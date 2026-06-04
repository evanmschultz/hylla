package bage

import (
	"github.com/hylla-io/bage/pkg/bage"
)

// langForPath routes a file path to the corresponding source language by delegating
// directly to bage.LangForPath. The function covers both extension matching
// (e.g., .go → LangGo) and basename-based selection (e.g., Dockerfile, Makefile).
//
// bage.LangForPath guarantees a non-Unknown result: any unknown extension falls back
// to LangText (grammar-free, lossless round-trip). This adapter does not maintain
// its own extension table; bage owns the language-to-file-type mapping.
//
// See bage/main/HYLLA_NODE_CONTRACT.md and SPEC §6 for the language semantics.
func langForPath(path string) bage.Lang {
	return bage.LangForPath(path)
}
