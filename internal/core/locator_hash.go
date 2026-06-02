package core

import (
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
// to compute deterministic hashes for region_hash and file_norm_hash. The rule, in order:
//
//  1. normalize line endings to LF by dropping every carriage return (\r);
//  2. strip trailing horizontal whitespace ([ \t\r]) immediately before each LF and at EOF;
//  3. strip ALL consecutive leading UTF-8 BOMs (0xEF 0xBB 0xBF) — LAST.
//
// The ORDER is load-bearing for idempotency (and region_hash stability): BOM stripping runs
// last, on the CR-free output, so a \r embedded in a BOM byte run cannot re-form a leading BOM
// after the strip; and ALL leading BOMs are stripped, not just one. This ensures
// normalize(normalize(x)) == normalize(x) and matches bage's canonical Normalize.
func normalizeBytes(b []byte) []byte {
	if len(b) == 0 {
		return b
	}

	// Steps 1 & 2: drop all \r, and buffer any run of horizontal whitespace until
	// a non-whitespace, non-LF byte proves it was interior. Buffered whitespace
	// before an LF or at EOF is discarded.
	out := make([]byte, 0, len(b))
	pending := make([]byte, 0, 16) // buffered ' '/'\t' that may be interior
	bom := []byte{0xEF, 0xBB, 0xBF}

	for _, c := range b {
		switch c {
		case '\r':
			// Dropped entirely; also counts toward trailing-ws stripping.
		case ' ', '\t':
			pending = append(pending, c)
		case '\n':
			// Trailing horizontal whitespace before the newline is discarded.
			pending = pending[:0]
			out = append(out, '\n')
		default:
			// Interior whitespace is real: flush it verbatim, then the byte.
			out = append(out, pending...)
			pending = pending[:0]
			out = append(out, c)
		}
	}
	// Any whitespace pending at EOF is trailing and discarded.

	// Step 3: strip every consecutive leading UTF-8 BOM — done LAST, after \r removal,
	// on purpose. A \r embedded inside the BOM byte run (e.g. EF BB \r BF) would otherwise
	// be removed by the loop above and re-form a leading BOM that an earlier strip had already
	// walked past, breaking idempotency. Doing it on the CR-free output guarantees the result
	// never begins with a BOM, so re-normalizing is a fixpoint.
	for len(out) >= len(bom) && out[0] == bom[0] && out[1] == bom[1] && out[2] == bom[2] {
		out = out[len(bom):]
	}

	return out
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
