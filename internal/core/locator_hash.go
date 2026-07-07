package core

import (
	"github.com/hylla-io/bage/pkg/bage"
)

// FilePath is the canonical file-path value type — the which-file component of a
// locator bundle. It is an alias for clarity and domain modeling; the underlying
// value is the absolute or relative file path as read from the source tree.
//
// Per SPEC §6.7.5 and HYLLA_NODE_CONTRACT.md §1, every code/doc Tier-1 node
// carries a FilePath (universal-optional on the node, non-empty when Position != nil).
type FilePath string

// normalizeBytes applies the shared normalization rule (SPEC §6.7.5, HYLLA_NODE_CONTRACT.md §4)
// to compute deterministic hashes for region_hash and file_norm_hash. The canonical logic
// lives in bage.Normalize (single source of truth, HYLLA_NODE_CONTRACT §4). The rule, in order:
//
//  1. normalize line endings to LF by dropping every carriage return (\r);
//  2. strip trailing horizontal whitespace ([ \t\r]) immediately before each LF and at EOF;
//  3. strip ALL consecutive leading UTF-8 BOMs (0xEF 0xBB 0xBF) — LAST.
//
// The ORDER is load-bearing for idempotency (and region_hash stability): BOM stripping runs
// last, on the CR-free output, so a \r embedded in a BOM byte run cannot re-form a leading BOM
// after the strip; and ALL leading BOMs are stripped, not just one. This ensures
// normalize(normalize(x)) == normalize(x).
func normalizeBytes(b []byte) []byte {
	return bage.Normalize(b)
}

// RawFileHash computes the xxHash64 of the raw file bytes (NO normalization).
// The canonical logic lives in bage.RawHash (single source of truth, HYLLA_NODE_CONTRACT §4).
// This hash is the AUTHORITATIVE byte-offset validity gate per SPEC §6.7.5:
// if the live file hashes to this value, every stored byte range from that file
// is still valid. Normalizing the hash would defeat its purpose as an offset gate.
//
// Returns a 16-character zero-padded lowercase hex string.
func RawFileHash(rawBytes []byte) string {
	return bage.RawHash(bage.XXHasher{}, rawBytes)
}

// NormFileHash computes the xxHash64 of the normalized file bytes.
// The canonical logic lives in bage.NormHash (single source of truth, HYLLA_NODE_CONTRACT §4).
// This hash is the drift CLASSIFIER per SPEC §6.7.5: when file_raw_hash
// mismatches but file_norm_hash matches, the drift is whitespace-only and
// can be resolved cheaply from the graph; when file_norm_hash mismatches,
// real content has changed.
//
// Returns a 16-character zero-padded lowercase hex string.
func NormFileHash(rawBytes []byte) string {
	return bage.NormHash(bage.XXHasher{}, rawBytes)
}

// RegionHash computes the xxHash64 of the normalized region bytes.
// The canonical logic lives in bage.RegionHash (single source of truth, HYLLA_NODE_CONTRACT §4).
// This is the per-node drift check used by Båge to detect if a node's
// semantic content has changed (independent of byte-offset changes).
// The hash is computed over the NORMALIZED bytes so whitespace-only
// changes do not trigger a region_hash mismatch.
//
// Returns a 16-character zero-padded lowercase hex string.
func RegionHash(regionBytes []byte) string {
	return bage.RegionHash(regionBytes, 0, len(regionBytes))
}
