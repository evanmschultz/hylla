package golang

import "testing"

// TestPositionToUTF16_RoundTripASCII verifies ASCII positions round-trip.
func TestPositionToUTF16_RoundTripASCII(t *testing.T) {
	source := []byte("hello\nworld")
	pos := Position{Line: 1, Column: 3}

	utf16Pos := PositionToUTF16(pos, source)
	back := PositionFromUTF16(utf16Pos, source)

	if back != pos {
		t.Fatalf("expected %v, got %v", pos, back)
	}
}

// TestPositionToUTF16_RoundTripUnicode verifies UTF-16 conversions handle multibyte runes.
func TestPositionToUTF16_RoundTripUnicode(t *testing.T) {
	source := []byte("π🙂a\n")

	pos := Position{Line: 0, Column: 2}
	utf16Pos := PositionToUTF16(pos, source)
	if utf16Pos.Column != 1 {
		t.Fatalf("expected utf16 column 1, got %d", utf16Pos.Column)
	}
	back := PositionFromUTF16(utf16Pos, source)
	if back.Column != pos.Column {
		t.Fatalf("expected byte column %d, got %d", pos.Column, back.Column)
	}

	posAfter := Position{Line: 0, Column: 6}
	utf16After := PositionToUTF16(posAfter, source)
	if utf16After.Column != 3 {
		t.Fatalf("expected utf16 column 3, got %d", utf16After.Column)
	}
	backAfter := PositionFromUTF16(utf16After, source)
	if backAfter.Column != posAfter.Column {
		t.Fatalf("expected byte column %d, got %d", posAfter.Column, backAfter.Column)
	}
}

// TestOffsetForPosition verifies byte offsets for line/column pairs.
func TestOffsetForPosition(t *testing.T) {
	source := []byte("abc\ndef")
	offset, ok := OffsetForPosition(source, Position{Line: 1, Column: 2})
	if !ok {
		t.Fatalf("expected offset")
	}
	if offset != 6 {
		t.Fatalf("expected offset 6, got %d", offset)
	}
}

// TestBytesForRange verifies range slicing across lines.
func TestBytesForRange(t *testing.T) {
	source := []byte("one\ntwo\nthree")
	span, ok := BytesForRange(source, Range{
		Start: Position{Line: 0, Column: 1},
		End:   Position{Line: 1, Column: 2},
	})
	if !ok {
		t.Fatalf("expected span")
	}
	if string(span) != "ne\ntw" {
		t.Fatalf("expected %q, got %q", "ne\ntw", string(span))
	}
}
