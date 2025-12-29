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
