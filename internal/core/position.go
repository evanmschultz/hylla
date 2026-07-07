package core

// Position captures the byte-addressed region of a code/doc node's source text.
// Every Position represents a byte range [StartByte, EndByte) in UTF-8 encoding
// with accompanying line and column metadata for source editors. The Position is
// the authoritative locator for a parsed region, independent of any parser — Båge
// uses it to locate, display, and round-trip source edits without re-parsing.
//
// Byte offsets (StartByte, EndByte) are AUTHORITATIVE and REQUIRED: they are the
// only values that survive normalization (whitespace / BOM changes in the file do
// not invalidate them, though file_raw_hash will differ). Line and column are
// provided for editor convenience and recovery (they are secondary derived values).
//
// Indexing:
//   - StartByte, EndByte: 0-indexed, [StartByte, EndByte) half-open interval
//     (StartByte inclusive, EndByte exclusive).
//   - StartLine, EndLine: 1-indexed (line 1 = first line); half-open
//     [StartLine, EndLine) interval.
//   - StartCol, EndCol: 0-indexed UTF-8 byte column; half-open interval.
//
// Zero value: A zero Position{} is valid and represents an empty region at byte
// offset 0. It is permissible for a node to have no byte-addressed region (e.g.
// OOXML, concept, paper nodes carry nil Position; doc.Section nodes may carry
// non-nil if they have text content).
//
// Authoritative source: SPEC §6.7.5 (locator contract). Supporting ref:
// POLYGLOT_GDD_DESIGN_NOTES.md §XX.8, bage/main/HYLLA_NODE_CONTRACT.md.
type Position struct {
	// StartByte is the 0-indexed byte offset of the region's start in the
	// source file, measured in UTF-8 bytes. [StartByte, EndByte) is the
	// authoritative half-open interval.
	StartByte int

	// EndByte is the 0-indexed byte offset of the region's end in the source
	// file, measured in UTF-8 bytes. Half-open: EndByte is exclusive.
	EndByte int

	// StartLine is the 1-indexed line number of the region's start.
	// Line 1 = first line of the file.
	StartLine int

	// EndLine is the 1-indexed line number of the region's end.
	// Half-open: [StartLine, EndLine).
	EndLine int

	// StartCol is the 0-indexed UTF-8 byte column of the region's start
	// on its line.
	StartCol int

	// EndCol is the 0-indexed UTF-8 byte column of the region's end on
	// its line. Half-open: [StartCol, EndCol).
	EndCol int
}
