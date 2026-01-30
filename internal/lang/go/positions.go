// Package golang provides Go-specific DTOs for language adapters.
package golang

import (
	"unicode/utf16"
	"unicode/utf8"
)

// PositionToUTF16 converts a byte-based position to UTF-16 columns for LSP.
func PositionToUTF16(pos Position, src []byte) Position {
	line := lineBytes(src, pos.Line)
	if line == nil {
		return pos
	}
	return Position{
		Line:   pos.Line,
		Column: byteColumnToUTF16(line, pos.Column),
	}
}

// PositionFromUTF16 converts a UTF-16 LSP position into a byte-based column.
func PositionFromUTF16(pos Position, src []byte) Position {
	line := lineBytes(src, pos.Line)
	if line == nil {
		return pos
	}
	return Position{
		Line:   pos.Line,
		Column: utf16ColumnToByte(line, pos.Column),
	}
}

// lineBytes returns the raw bytes for a line index.
func lineBytes(src []byte, line int) []byte {
	start, end, ok := lineBounds(src, line)
	if !ok {
		return nil
	}
	return src[start:end]
}

// lineBounds returns start/end byte offsets for a line.
func lineBounds(src []byte, line int) (int, int, bool) {
	if line < 0 {
		return 0, 0, false
	}
	start := 0
	current := 0
	for i, b := range src {
		if b == '\n' {
			if current == line {
				return start, i, true
			}
			current++
			start = i + 1
		}
	}
	if current == line {
		return start, len(src), true
	}
	return 0, 0, false
}

// OffsetForPosition returns the byte offset for a Position in the source.
func OffsetForPosition(src []byte, pos Position) (int, bool) {
	start, end, ok := lineBounds(src, pos.Line)
	if !ok {
		return 0, false
	}
	if pos.Column < 0 {
		return 0, false
	}
	if pos.Column > end-start {
		return 0, false
	}
	return start + pos.Column, true
}

// BytesForRange returns the source bytes for a given range.
func BytesForRange(src []byte, r Range) ([]byte, bool) {
	start, ok := OffsetForPosition(src, r.Start)
	if !ok {
		return nil, false
	}
	end, ok := OffsetForPosition(src, r.End)
	if !ok {
		return nil, false
	}
	if end < start {
		return nil, false
	}
	return src[start:end], true
}

// byteColumnToUTF16 converts a byte column to UTF-16 code units.
func byteColumnToUTF16(line []byte, column int) int {
	if column < 0 {
		return 0
	}
	if column > len(line) {
		column = len(line)
	}
	segment := line[:column]
	units := 0
	for len(segment) > 0 {
		r, size := utf8.DecodeRune(segment)
		if size == 0 {
			break
		}
		if r == utf8.RuneError && size == 1 {
			units++
			segment = segment[size:]
			continue
		}
		width := utf16.RuneLen(r)
		if width < 0 {
			width = 1
		}
		units += width
		segment = segment[size:]
	}
	return units
}

// utf16ColumnToByte converts a UTF-16 code unit offset to a byte column.
func utf16ColumnToByte(line []byte, column int) int {
	if column < 0 {
		return 0
	}
	units := 0
	offset := 0
	for len(line) > 0 {
		r, size := utf8.DecodeRune(line)
		if size == 0 {
			break
		}
		width := utf16.RuneLen(r)
		if width < 0 {
			width = 1
		}
		if units+width > column {
			return offset
		}
		units += width
		offset += size
		line = line[size:]
	}
	return offset
}
