package core

import (
	"bytes"
	"fmt"

	"github.com/cespare/xxhash/v2"
)

// FilePath is the canonical file-path value type — the which-file component of a
// locator bundle. It is an alias for clarity and domain modeling; the underlying
// value is the absolute or relative file path as read from the source tree.
//
// Per SPEC §6.7.5 and HYLLA_NODE_CONTRACT.md §1, every code/doc Tier-1 node
// carries a FilePath (universal-optional on the node, non-empty when Position != nil).
type FilePath string

// normalizeBytes applies the shared normalization rule (SPEC §6.7.5, HYLLA_NODE_CONTRACT.md §4)
// to compute deterministic hashes for region_hash and file_norm_hash. The rule:
//
//  1. Normalize line endings to LF (strip \r).
//  2. Strip a BOM if present (U+FEFF).
//  3. Strip trailing horizontal whitespace per line: `[ \t\r]+(?=\n|$)` → "".
//
// This matches oh-my-pi's normalization verbatim.
func normalizeBytes(b []byte) []byte {
	if len(b) == 0 {
		return b
	}

	// Step 1: strip \r (normalize to LF).
	b = bytes.ReplaceAll(b, []byte("\r\n"), []byte("\n"))
	b = bytes.ReplaceAll(b, []byte("\r"), []byte("\n"))

	// Step 2: strip BOM if present at the start.
	if len(b) >= 3 && b[0] == 0xEF && b[1] == 0xBB && b[2] == 0xBF {
		b = b[3:]
	}

	// Step 3: strip trailing horizontal whitespace per line.
	lines := bytes.Split(b, []byte("\n"))
	for i, line := range lines {
		// Strip trailing [ \t\r] from each line.
		lines[i] = bytes.TrimRight(line, " \t\r")
	}
	b = bytes.Join(lines, []byte("\n"))

	return b
}

// xxHashHex computes the xxHash64 of the given bytes and returns the result
// as a 16-character zero-padded lowercase hex string. This is the canonical
// format per SPEC §6.7.5 and HYLLA_NODE_CONTRACT.md §4 — exact width 16,
// zero-padded, lowercase — so the string form is reproducible bit-for-bit.
func xxHashHex(b []byte) string {
	h := xxhash.New()
	h.Write(b)
	sum := h.Sum64()
	return fmt.Sprintf("%016x", sum)
}

// RawFileHash computes the xxHash64 of the raw file bytes (NO normalization).
// This hash is the AUTHORITATIVE byte-offset validity gate per SPEC §6.7.5:
// if the live file hashes to this value, every stored byte range from that file
// is still valid. Normalizing the hash would defeat its purpose as an offset gate.
//
// Returns a 16-character zero-padded lowercase hex string.
func RawFileHash(rawBytes []byte) string {
	return xxHashHex(rawBytes)
}

// NormFileHash computes the xxHash64 of the normalized file bytes.
// This hash is the drift CLASSIFIER per SPEC §6.7.5: when file_raw_hash
// mismatches but file_norm_hash matches, the drift is whitespace-only and
// can be resolved cheaply from the graph; when file_norm_hash mismatches,
// real content has changed.
//
// Returns a 16-character zero-padded lowercase hex string.
func NormFileHash(rawBytes []byte) string {
	normalized := normalizeBytes(rawBytes)
	return xxHashHex(normalized)
}

// RegionHash computes the xxHash64 of the normalized region bytes.
// This is the per-node drift check used by Båge to detect if a node's
// semantic content has changed (independent of byte-offset changes).
// The hash is computed over the NORMALIZED bytes so whitespace-only
// changes do not trigger a region_hash mismatch.
//
// Returns a 16-character zero-padded lowercase hex string.
func RegionHash(regionBytes []byte) string {
	normalized := normalizeBytes(regionBytes)
	return xxHashHex(normalized)
}
