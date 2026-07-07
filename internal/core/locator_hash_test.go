package core

import (
	"bytes"
	"strings"
	"testing"
)

// TestRawFileHash_EmptyBytes verifies empty input hashes consistently.
func TestRawFileHash_EmptyBytes(t *testing.T) {
	rawHash := RawFileHash([]byte{})
	// xxHash64({}) = 0xef46db3751d8e999 per library docs
	want := "ef46db3751d8e999"
	if rawHash != want {
		t.Errorf("RawFileHash([]byte{}): got %q, want %q", rawHash, want)
	}
}

// TestRawFileHash_SimpleASCII verifies raw hash of plain ASCII text.
func TestRawFileHash_SimpleASCII(t *testing.T) {
	text := "hello world"
	rawHash := RawFileHash([]byte(text))
	// Hash must be 16 characters, lowercase hex, zero-padded
	if len(rawHash) != 16 {
		t.Errorf("RawFileHash(%q): length %d, want 16", text, len(rawHash))
	}
	for _, ch := range rawHash {
		if (ch < '0' || ch > '9') && (ch < 'a' || ch > 'f') {
			t.Errorf("RawFileHash(%q): contains non-hex char %q", text, ch)
		}
	}
}

// TestRawFileHash_PreservesRawBytes verifies that RawFileHash does NOT normalize.
// A file with \r\n (CRLF) should hash differently from \n (LF) alone.
func TestRawFileHash_PreservesRawBytes(t *testing.T) {
	lf := []byte("line1\nline2\n")
	crlf := []byte("line1\r\nline2\r\n")

	hashLF := RawFileHash(lf)
	hashCRLF := RawFileHash(crlf)

	if hashLF == hashCRLF {
		t.Errorf("RawFileHash: LF and CRLF should differ; both got %q", hashLF)
	}
}

// TestRawFileHash_TrailingWhitespaceDiffers verifies that raw hash includes trailing spaces.
func TestRawFileHash_TrailingWhitespaceDiffers(t *testing.T) {
	noTrail := []byte("hello")
	withTrail := []byte("hello  ")

	hashNoTrail := RawFileHash(noTrail)
	hashWithTrail := RawFileHash(withTrail)

	if hashNoTrail == hashWithTrail {
		t.Errorf("RawFileHash: should differ with/without trailing whitespace; both got %q", hashNoTrail)
	}
}

// TestNormFileHash_EmptyBytes verifies normalized hash of empty input.
func TestNormFileHash_EmptyBytes(t *testing.T) {
	normHash := NormFileHash([]byte{})
	// Empty normalized bytes also hash to xxHash64({}) = 0xef46db3751d8e999
	want := "ef46db3751d8e999"
	if normHash != want {
		t.Errorf("NormFileHash([]byte{}): got %q, want %q", normHash, want)
	}
}

// TestNormFileHash_StripsCRLF verifies that CRLF and LF normalize to the same hash.
func TestNormFileHash_StripsCRLF(t *testing.T) {
	lf := []byte("line1\nline2\n")
	crlf := []byte("line1\r\nline2\r\n")

	hashLF := NormFileHash(lf)
	hashCRLF := NormFileHash(crlf)

	if hashLF != hashCRLF {
		t.Errorf("NormFileHash: LF %q and CRLF %q should normalize to same hash", hashLF, hashCRLF)
	}
}

// TestNormFileHash_StripsBOM verifies that BOM (U+FEFF) is stripped.
func TestNormFileHash_StripsBOM(t *testing.T) {
	// UTF-8 BOM: 0xEF 0xBB 0xBF
	withBOM := []byte("\xef\xbb\xbfhello")
	withoutBOM := []byte("hello")

	hashWithBOM := NormFileHash(withBOM)
	hashWithoutBOM := NormFileHash(withoutBOM)

	if hashWithBOM != hashWithoutBOM {
		t.Errorf("NormFileHash: BOM %q and no-BOM %q should normalize to same hash", hashWithBOM, hashWithoutBOM)
	}
}

// TestNormFileHash_StripTrailingWhitespace verifies trailing spaces/tabs are stripped.
func TestNormFileHash_StripTrailingWhitespace(t *testing.T) {
	noTrail := []byte("hello")
	withTrail := []byte("hello  \t  ")
	// Both normalize to "hello" (no newline in this test), so should hash the same
	hashNoTrail := NormFileHash(noTrail)
	hashWithTrail := NormFileHash(withTrail)

	if hashNoTrail != hashWithTrail {
		t.Errorf("NormFileHash: no-trail %q and with-trail %q should normalize to same hash", hashNoTrail, hashWithTrail)
	}
}

// TestNormFileHash_StripTrailingWhitespacePerLine verifies each line is independently trimmed.
func TestNormFileHash_StripTrailingWhitespacePerLine(t *testing.T) {
	line1Trail := []byte("line1  \nline2  ")
	line1NoTrail := []byte("line1\nline2")

	hashLine1Trail := NormFileHash(line1Trail)
	hashLine1NoTrail := NormFileHash(line1NoTrail)

	if hashLine1Trail != hashLine1NoTrail {
		t.Errorf("NormFileHash: per-line trim: got %q and %q, want same", hashLine1Trail, hashLine1NoTrail)
	}
}

// TestNormFileHash_BOMAndCRLFCombined verifies BOM + CRLF are both stripped.
func TestNormFileHash_BOMAndCRLFCombined(t *testing.T) {
	bomCRLF := []byte("\xef\xbb\xbfline1\r\nline2\r\n")
	plain := []byte("line1\nline2\n")

	hashBOMCRLF := NormFileHash(bomCRLF)
	hashPlain := NormFileHash(plain)

	if hashBOMCRLF != hashPlain {
		t.Errorf("NormFileHash: BOM+CRLF %q and plain %q should normalize to same hash", hashBOMCRLF, hashPlain)
	}
}

// TestNormFileHash_TrailingCR verifies that bare \r (old Mac style) is dropped.
// Per bage's canonical Normalize, ALL \r are dropped (not converted to \n).
// This means old Mac files with bare \r line endings lose their structure.
// While unusual in modern workflows, this matches bage's rule and is idempotent.
func TestNormFileHash_TrailingCR(t *testing.T) {
	// Old Mac style: \r as line ending → dropped entirely, becomes "line1line2"
	oldMac := []byte("line1\rline2\r")
	// Expected normalized form: \r dropped, no newlines remain
	expectedNormalized := []byte("line1line2")

	// Normalize and verify the structure matches
	normalized := normalizeBytes(oldMac)
	if !bytes.Equal(normalized, expectedNormalized) {
		t.Errorf("NormFileHash old Mac: got %q, want %q", normalized, expectedNormalized)
	}
}

// TestRegionHash_EmptyBytes verifies region hash of empty input.
func TestRegionHash_EmptyBytes(t *testing.T) {
	regionHash := RegionHash([]byte{})
	want := "ef46db3751d8e999"
	if regionHash != want {
		t.Errorf("RegionHash([]byte{}): got %q, want %q", regionHash, want)
	}
}

// TestRegionHash_SimpleFunction verifies region hash of a code snippet.
func TestRegionHash_SimpleFunction(t *testing.T) {
	funcCode := []byte(`func hello() {
	return "world"
}`)
	regionHash := RegionHash(funcCode)
	if len(regionHash) != 16 {
		t.Errorf("RegionHash: length %d, want 16", len(regionHash))
	}
}

// TestRegionHash_NormalizesCRLF verifies region hash treats CRLF and LF the same.
func TestRegionHash_NormalizesCRLF(t *testing.T) {
	lf := []byte("func() {\n}")
	crlf := []byte("func() {\r\n}")

	hashLF := RegionHash(lf)
	hashCRLF := RegionHash(crlf)

	if hashLF != hashCRLF {
		t.Errorf("RegionHash: LF %q and CRLF %q should be same", hashLF, hashCRLF)
	}
}

// TestRegionHash_NormalizesTrailingWhitespace verifies region hash ignores trailing spaces.
func TestRegionHash_NormalizesTrailingWhitespace(t *testing.T) {
	code := []byte("func hello() {")
	codeTrail := []byte("func hello() {  \t  ")

	hashCode := RegionHash(code)
	hashCodeTrail := RegionHash(codeTrail)

	if hashCode != hashCodeTrail {
		t.Errorf("RegionHash: no-trail %q and with-trail %q should be same", hashCode, hashCodeTrail)
	}
}

// TestRawVsNorm_Consistency verifies that RawFileHash and NormFileHash
// are different functions (raw is not normalized, norm is).
func TestRawVsNorm_Consistency(t *testing.T) {
	content := []byte("hello  \r\nworld  \r\n")

	rawHash := RawFileHash(content)
	normHash := NormFileHash(content)

	if rawHash == normHash {
		t.Errorf("RawFileHash and NormFileHash: should differ on content with trailing spaces and CRLF; both got %q", rawHash)
	}

	// Verify they're both valid hex strings
	for _, h := range []string{rawHash, normHash} {
		if len(h) != 16 {
			t.Errorf("hash length: got %d, want 16", len(h))
		}
		for _, ch := range h {
			if (ch < '0' || ch > '9') && (ch < 'a' || ch > 'f') {
				t.Errorf("hash contains non-hex char %q", ch)
			}
		}
	}
}

// TestRawVsNormVsRegion_AllDifferent verifies that the three hash functions
// can produce different results for the same content.
func TestRawVsNormVsRegion_AllDifferent(t *testing.T) {
	content := []byte("line1  \r\nline2  \r\n")

	rawHash := RawFileHash(content)
	normHash := NormFileHash(content)
	regionHash := RegionHash(content)

	// Raw and norm should differ (trailing whitespace, CRLF)
	if rawHash == normHash {
		t.Errorf("RawFileHash %q should differ from NormFileHash %q", rawHash, normHash)
	}

	// Norm and region should be the same (both normalized)
	if normHash != regionHash {
		t.Errorf("NormFileHash %q should equal RegionHash %q", normHash, regionHash)
	}
}

// TestHash_Deterministic verifies that hashing the same bytes twice yields the same hash.
func TestHash_Deterministic(t *testing.T) {
	content := []byte("deterministic content")

	rawHash1 := RawFileHash(content)
	rawHash2 := RawFileHash(content)
	if rawHash1 != rawHash2 {
		t.Errorf("RawFileHash: not deterministic: %q vs %q", rawHash1, rawHash2)
	}

	normHash1 := NormFileHash(content)
	normHash2 := NormFileHash(content)
	if normHash1 != normHash2 {
		t.Errorf("NormFileHash: not deterministic: %q vs %q", normHash1, normHash2)
	}

	regionHash1 := RegionHash(content)
	regionHash2 := RegionHash(content)
	if regionHash1 != regionHash2 {
		t.Errorf("RegionHash: not deterministic: %q vs %q", regionHash1, regionHash2)
	}
}

// TestHash_LargeBinary verifies hashing works on large binary-ish data.
func TestHash_LargeBinary(t *testing.T) {
	// Create a 1MB buffer with repeated pattern
	largeData := []byte(strings.Repeat("hello world ", 100_000))

	rawHash := RawFileHash(largeData)
	normHash := NormFileHash(largeData)
	regionHash := RegionHash(largeData)

	if len(rawHash) != 16 || len(normHash) != 16 || len(regionHash) != 16 {
		t.Errorf("large data hashes: raw %d, norm %d, region %d; want all 16",
			len(rawHash), len(normHash), len(regionHash))
	}
}

// TestHash_HexFormat verifies all hashes are lowercase hex with correct padding.
func TestHash_HexFormat(t *testing.T) {
	content := []byte("test content")

	tests := []struct {
		name string
		hash string
	}{
		{"RawFileHash", RawFileHash(content)},
		{"NormFileHash", NormFileHash(content)},
		{"RegionHash", RegionHash(content)},
	}

	for _, tt := range tests {
		if len(tt.hash) != 16 {
			t.Errorf("%s: length %d, want 16", tt.name, len(tt.hash))
		}
		for i, ch := range tt.hash {
			if (ch < '0' || ch > '9') && (ch < 'a' || ch > 'f') {
				t.Errorf("%s: char %d is %q (non-hex)", tt.name, i, ch)
			}
			// Verify no uppercase
			if ch >= 'A' && ch <= 'F' {
				t.Errorf("%s: char %d is uppercase %q, want lowercase", tt.name, i, ch)
			}
		}
	}
}

// TestFilePathType verifies FilePath is usable as a string type.
func TestFilePathType(t *testing.T) {
	var fp FilePath = "internal/core/locator_hash.go"
	if string(fp) != "internal/core/locator_hash.go" {
		t.Errorf("FilePath: got %q, want %q", string(fp), "internal/core/locator_hash.go")
	}

	// Verify it's an alias (can be compared directly)
	fp2 := FilePath("internal/core/locator_hash.go")
	if fp != fp2 {
		t.Errorf("FilePath comparison: got %q != %q", fp, fp2)
	}
}

// TestRealisticScenario_GoFile simulates a Go source file with CRLF and trailing spaces.
func TestRealisticScenario_GoFile(t *testing.T) {
	// Simulate a Go file with Windows CRLF + trailing spaces on some lines
	goFile := []byte("package core\r\n\r\nfunc Test() {  \r\n\treturn nil  \r\n}\r\n")

	rawHash := RawFileHash(goFile)
	normHash := NormFileHash(goFile)

	// Raw and norm should differ
	if rawHash == normHash {
		t.Errorf("Go file: raw and norm hashes should differ")
	}

	// Verify format
	if len(rawHash) != 16 || len(normHash) != 16 {
		t.Errorf("Go file: hash lengths raw=%d, norm=%d; want both 16", len(rawHash), len(normHash))
	}

	// A node extracted from this file should use normalized hash
	nodeContent := []byte("func Test() {  ")
	nodeHash := RegionHash(nodeContent)
	nodeHashNoTrail := RegionHash([]byte("func Test() {"))
	// These should hash the same after normalization
	if nodeHash != nodeHashNoTrail {
		t.Errorf("Go file node: hashes %q and %q should be same after normalization", nodeHash, nodeHashNoTrail)
	}
}

// TestDriftDetection_WhitespaceOnly simulates Båge's drift check with whitespace-only change.
func TestDriftDetection_WhitespaceOnly(t *testing.T) {
	// Original file from ingest
	original := []byte("func hello() {\n  return true\n}\n")

	// File after user adds trailing spaces (whitespace-only drift)
	drifted := []byte("func hello() {\n  return true  \n}\n")

	origRawHash := RawFileHash(original)
	origNormHash := NormFileHash(original)

	driftRawHash := RawFileHash(drifted)
	driftNormHash := NormFileHash(drifted)

	// Raw hashes should differ (bytes changed)
	if origRawHash == driftRawHash {
		t.Errorf("whitespace drift: raw hashes should differ")
	}

	// Norm hashes should be the same (semantic content unchanged)
	if origNormHash != driftNormHash {
		t.Errorf("whitespace drift: norm hashes should match; orig %q, drifted %q", origNormHash, driftNormHash)
	}
}

// TestDriftDetection_ContentChange simulates Båge's drift check with real content change.
func TestDriftDetection_ContentChange(t *testing.T) {
	// Original file
	original := []byte("func hello() {\n  return true\n}\n")

	// File after user changes the return value (real drift)
	changed := []byte("func hello() {\n  return false\n}\n")

	origNormHash := NormFileHash(original)
	changedNormHash := NormFileHash(changed)

	// Norm hashes should differ (semantic content changed)
	if origNormHash == changedNormHash {
		t.Errorf("content change: norm hashes should differ; both got %q", origNormHash)
	}
}

// TestSpecCompliance_HexFormat verifies the hex format matches SPEC §6.7.5:
// "encoding every digest as 16-character zero-padded lowercase hex".
func TestSpecCompliance_HexFormat(t *testing.T) {
	// Test that small hashes are zero-padded to 16 chars
	// xxHash64(0x0000000000000001) in hex is "0000000000000001" (16 chars, zero-padded)
	//
	// We can't easily construct a specific xxHash input to get a particular output,
	// but we can verify the format is always 16 chars, lowercase, hex.
	testCases := [][]byte{
		[]byte(""),
		[]byte("a"),
		[]byte("short"),
		[]byte("this is a longer test string"),
		[]byte("\x00\x01\x02"),
		[]byte("UTF-8: café"),
	}

	for _, content := range testCases {
		for _, hashFn := range []struct {
			name string
			fn   func([]byte) string
		}{
			{"RawFileHash", RawFileHash},
			{"NormFileHash", NormFileHash},
			{"RegionHash", RegionHash},
		} {
			h := hashFn.fn(content)
			if len(h) != 16 {
				t.Errorf("%s(%q): length %d, want 16", hashFn.name, content, len(h))
			}
			// Check all chars are lowercase hex
			for i, ch := range h {
				if !((ch >= '0' && ch <= '9') || (ch >= 'a' && ch <= 'f')) {
					t.Errorf("%s(%q): char %d is %q (non-hex or uppercase)", hashFn.name, content, i, ch)
				}
			}
		}
	}
}

// TestNormalization_ComplexLineEndings tests line ending normalization per bage's rule.
// LF (Unix) and CRLF (Windows) should normalize to the same result.
// Bare \r (old Mac) is dropped entirely (not converted to \n), so it differs.
func TestNormalization_ComplexLineEndings(t *testing.T) {
	// These should all normalize to the same result (line1\nline2\nline3\n)
	// Both use only \n or \r\n (proper CRLF); no bare \r
	unixLike := [][]byte{
		[]byte("line1\nline2\nline3\n"),       // LF (Unix)
		[]byte("line1\r\nline2\r\nline3\r\n"), // CRLF (Windows)
	}

	// Old Mac (bare \r) should differ — \r is dropped, not converted to \n
	oldMac := []byte("line1\rline2\rline3\r")

	// Compute hashes
	hashes := make([]string, len(unixLike))
	for i, v := range unixLike {
		hashes[i] = NormFileHash(v)
	}
	oldMacHash := NormFileHash(oldMac)

	// Unix-like variants should all match each other
	if hashes[0] != hashes[1] {
		t.Errorf("LF and CRLF should normalize the same; LF=%q, CRLF=%q", hashes[0], hashes[1])
	}

	// Old Mac should differ from Unix-like (no newlines after \r drop)
	if oldMacHash == hashes[0] {
		t.Errorf("old Mac should differ from Unix-like; both got %q", oldMacHash)
	}
}

// TestNormalization_BOMMissing_Still16Chars verifies that even BOMs that aren't
// the standard UTF-8 BOM are handled gracefully (only the UTF-8 BOM is stripped).
func TestNormalization_BOMMissing_Still16Chars(t *testing.T) {
	// Not a BOM: just three bytes that happen to match (but at the wrong position)
	notBOM := []byte("x\xef\xbb\xbfrest")

	h := NormFileHash(notBOM)
	if len(h) != 16 {
		t.Errorf("non-BOM case: hash length %d, want 16", len(h))
	}

	// Should differ from a content that starts with BOM
	bomContent := []byte("\xef\xbb\xbfxrest")
	h2 := NormFileHash(bomContent)

	if h == h2 {
		t.Errorf("BOM position matters: hashes should differ")
	}
}

// TestNormalization_Idempotency verifies that normalizing twice yields the same result.
// This is a fuzz-discovered invariant that BOM stripping must run LAST for correctness.
func TestNormalization_Idempotency(t *testing.T) {
	testCases := [][]byte{
		[]byte(""),
		[]byte("hello"),
		[]byte("\xef\xbb\xbfhello"),             // single BOM
		[]byte("\xef\xbb\xbf\xef\xbb\xbfhello"), // doubled BOM
		[]byte("\xef\xbb\xbf\xef\xbb\xbf\xef\xbb\xbftest"), // tripled BOM
		[]byte("\xef\xbb\xbfline1\r\nline2\r\n"),           // BOM + CRLF
		[]byte("line1  \nline2  \n"),                       // trailing spaces
		[]byte("\xef\xbb\xbfline1  \r\nline2  \r\n"),       // BOM + CRLF + trailing spaces
		[]byte("line1\r\nline2\r\n"),                       // CRLF
		[]byte("line1\rline2\r"),                           // CR (old Mac style)
	}

	for _, input := range testCases {
		once := normalizeBytes(input)
		twice := normalizeBytes(once)
		if !bytes.Equal(once, twice) {
			t.Errorf("idempotency failed for input %q: once=%q, twice=%q", input, once, twice)
		}
	}
}

// TestNormalization_DoubleBOM verifies that doubled BOMs are all stripped, matching single-BOM result.
func TestNormalization_DoubleBOM(t *testing.T) {
	noBOM := []byte("hello")
	singleBOM := []byte("\xef\xbb\xbfhello")
	doubleBOM := []byte("\xef\xbb\xbf\xef\xbb\xbfhello")

	hashNoBOM := NormFileHash(noBOM)
	hashSingleBOM := NormFileHash(singleBOM)
	hashDoubleBOM := NormFileHash(doubleBOM)

	if hashNoBOM != hashSingleBOM {
		t.Errorf("single BOM mismatch: no-BOM %q vs single-BOM %q", hashNoBOM, hashSingleBOM)
	}
	if hashNoBOM != hashDoubleBOM {
		t.Errorf("double BOM mismatch: no-BOM %q vs double-BOM %q", hashNoBOM, hashDoubleBOM)
	}
}

// TestNormalization_TripleBOM verifies that triples of BOMs are all stripped.
func TestNormalization_TripleBOM(t *testing.T) {
	noBOM := []byte("test")
	tripleBOM := []byte("\xef\xbb\xbf\xef\xbb\xbf\xef\xbb\xbftest")

	hashNoBOM := NormFileHash(noBOM)
	hashTripleBOM := NormFileHash(tripleBOM)

	if hashNoBOM != hashTripleBOM {
		t.Errorf("triple BOM: no-BOM %q vs triple-BOM %q", hashNoBOM, hashTripleBOM)
	}
}

// TestNormalization_BOMAndCRInternally verifies the edge case where a \r appears
// within or adjacent to BOM bytes (would re-form a BOM if BOM stripping ran before CR removal).
func TestNormalization_BOMAndCRInternally(t *testing.T) {
	// BOM followed by CRLF (not a problem, but ensure it works)
	bomCRLF := []byte("\xef\xbb\xbfline1\r\nline2\r\n")
	// Same without BOM
	plainCRLF := []byte("line1\r\nline2\r\n")

	h1 := NormFileHash(bomCRLF)
	h2 := NormFileHash(plainCRLF)

	if h1 != h2 {
		t.Errorf("BOM+CRLF: got %q, want %q", h1, h2)
	}
}

// TestNormalization_BOMAndTrailingWhitespace verifies BOM removal combines correctly with trailing-whitespace stripping.
func TestNormalization_BOMAndTrailingWhitespace(t *testing.T) {
	// BOM at start, trailing spaces on lines
	bomTrail := []byte("\xef\xbb\xbfline1  \nline2  \n")
	// Same content without BOM
	plainTrail := []byte("line1  \nline2  \n")
	// Same content with BOM, no trailing spaces
	bomNoTrail := []byte("\xef\xbb\xbfline1\nline2\n")

	h1 := NormFileHash(bomTrail)
	h2 := NormFileHash(plainTrail)
	h3 := NormFileHash(bomNoTrail)

	if h1 != h2 {
		t.Errorf("BOM+trailing: bom+trail %q vs plain+trail %q", h1, h2)
	}
	if h2 != h3 {
		t.Errorf("trailing whitespace: plain+trail %q vs plain+notrail %q", h2, h3)
	}
}

// TestNormalization_MixedBOMAndCRLFAndWhitespace combines all three edge cases.
func TestNormalization_MixedBOMAndCRLFAndWhitespace(t *testing.T) {
	// Complex: doubled BOM + CRLF + trailing spaces
	complex := []byte("\xef\xbb\xbf\xef\xbb\xbfline1  \r\nline2  \r\nline3\r\n")
	// Normalized form: no BOMs, LF only, no trailing spaces
	simple := []byte("line1\nline2\nline3\n")

	hComplex := NormFileHash(complex)
	hSimple := NormFileHash(simple)

	if hComplex != hSimple {
		t.Errorf("complex case: got %q, want %q", hComplex, hSimple)
	}
}

// TestNormalization_DirectByteComparison verifies normalizeBytes output directly.
func TestNormalization_DirectByteComparison(t *testing.T) {
	tests := []struct {
		input    []byte
		expected []byte
	}{
		{[]byte("hello"), []byte("hello")},
		{[]byte("\xef\xbb\xbfhello"), []byte("hello")},
		{[]byte("\xef\xbb\xbf\xef\xbb\xbfhello"), []byte("hello")},
		{[]byte("hello\r\nworld"), []byte("hello\nworld")},
		{[]byte("hello  \nworld"), []byte("hello\nworld")},
		{[]byte("\xef\xbb\xbfhello  \r\nworld  \r\n"), []byte("hello\nworld\n")},
		{[]byte(""), []byte("")},
	}

	for _, tt := range tests {
		got := normalizeBytes(tt.input)
		if !bytes.Equal(got, tt.expected) {
			t.Errorf("normalizeBytes(%q): got %q, want %q", tt.input, got, tt.expected)
		}
	}
}

// Benchmark tests

// BenchmarkRawFileHash_1KB benchmarks raw hash on a small file.
func BenchmarkRawFileHash_1KB(b *testing.B) {
	data := []byte(strings.Repeat("hello world ", 100))
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		RawFileHash(data)
	}
}

// BenchmarkNormFileHash_1KB benchmarks normalization + hash on a small file.
func BenchmarkNormFileHash_1KB(b *testing.B) {
	data := []byte(strings.Repeat("hello\r\nworld  ", 100))
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		NormFileHash(data)
	}
}

// BenchmarkRegionHash_1KB benchmarks region hash on a small region.
func BenchmarkRegionHash_1KB(b *testing.B) {
	data := []byte(strings.Repeat("func() {\n", 100))
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		RegionHash(data)
	}
}

// BenchmarkRawFileHash_1MB benchmarks raw hash on a large file.
func BenchmarkRawFileHash_1MB(b *testing.B) {
	data := []byte(strings.Repeat("hello world ", 100_000))
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		RawFileHash(data)
	}
}

// BenchmarkNormFileHash_1MB benchmarks normalization + hash on a large file.
func BenchmarkNormFileHash_1MB(b *testing.B) {
	data := []byte(strings.Repeat("hello\r\nworld  ", 100_000))
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		NormFileHash(data)
	}
}
