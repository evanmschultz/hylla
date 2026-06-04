package bage

import (
	"testing"

	"github.com/hylla-io/bage/pkg/bage"
)

func TestLangForPath_NativeGrammar(t *testing.T) {
	// Test that a file with a native grammar extension routes to the correct Lang constant.
	// .go → LangGo (supported in bage v0.1.0 with full grammar).
	cases := []struct {
		path     string
		expected bage.Lang
	}{
		{"main.go", bage.LangGo},
		{"helper.go", bage.LangGo},
		{"main.ts", bage.LangTypeScript},
		{"app.tsx", bage.LangTSX},
		{"index.js", bage.LangJavaScript},
		{"script.py", bage.LangPython},
		{"lib.rs", bage.LangRust},
		{"Main.java", bage.LangJava},
		{"main.c", bage.LangC},
		{"lib.cpp", bage.LangCPP},
		{"Program.cs", bage.LangCSharp},
		{"script.rb", bage.LangRuby},
		{"data.json", bage.LangJSON},
		{"index.html", bage.LangHTML},
		{"style.css", bage.LangCSS},
		{"config.yaml", bage.LangYAML},
		{"Makefile", bage.LangMakefile},
		{"script.sh", bage.LangBash},
		{"README.md", bage.LangMarkdown},
		{"config.toml", bage.LangTOML},
		{"data.xml", bage.LangXML},
	}

	for _, tc := range cases {
		t.Run(tc.path, func(t *testing.T) {
			got := langForPath(tc.path)
			if got != tc.expected {
				t.Errorf("langForPath(%q) = %v, want %v", tc.path, got, tc.expected)
			}
		})
	}
}

func TestLangForPath_UnknownExtensionFallback(t *testing.T) {
	// Test that unknown extensions fall back to LangText (grammar-free, lossless round-trip).
	// bage.LangForPath never returns LangUnknown; it falls back to text mode.
	cases := []struct {
		path string
	}{
		{"file.unknown"},
		{"data.xyz123"},
		{"noext"},
		{"archive.tar.gz"},
		{"backup.bak"},
	}

	for _, tc := range cases {
		t.Run(tc.path, func(t *testing.T) {
			got := langForPath(tc.path)
			// Unknown extensions must fall back to LangText, never LangUnknown.
			if got == bage.LangUnknown {
				t.Errorf("langForPath(%q) = LangUnknown, want LangText (fallback)", tc.path)
			}
			if got != bage.LangText {
				t.Errorf("langForPath(%q) = %v, want %v (grammar-free text fallback)", tc.path, got, bage.LangText)
			}
		})
	}
}

func TestLangForPath_BasenameArm(t *testing.T) {
	// Test that files identified by basename (not extension) route correctly.
	// bage.LangForPath uses a basename switch for special cases like Dockerfile, Makefile.
	// This tests the DIFFERENT CODE PATH than extension matching.
	cases := []struct {
		path     string
		expected bage.Lang
	}{
		{"Dockerfile", bage.LangText},   // bage v0.1.0: no Docker grammar, fallback to text
		{"Makefile", bage.LangMakefile}, // Makefile is recognized by basename
		{"makefile", bage.LangMakefile}, // Makefile (case-insensitive, depends on bage impl)
	}

	for _, tc := range cases {
		t.Run(tc.path, func(t *testing.T) {
			got := langForPath(tc.path)
			if got != tc.expected {
				t.Errorf("langForPath(%q) = %v, want %v (basename routing)", tc.path, got, tc.expected)
			}
		})
	}
}

func TestLangForPath_SCSS_Swift_Dockerfile_Fallback(t *testing.T) {
	// SCSS, .swift, and Dockerfile are not grammar-backed in bage v0.1.0.
	// They fall back to LangText (lossless but grammar-free).
	// This documents the expected behavior at the v0.1.0 release boundary.
	cases := []struct {
		path     string
		langName string // for clarity in error messages
	}{
		{"style.scss", "SCSS"},
		{"app.swift", "Swift"},
		{"Dockerfile", "Dockerfile"},
	}

	for _, tc := range cases {
		t.Run(tc.path, func(t *testing.T) {
			got := langForPath(tc.path)
			// All should fall back to text in v0.1.0 (no grammar support).
			if got != bage.LangText {
				t.Errorf("langForPath(%q) [%s] = %v, want %v (v0.1.0 lossless text fallback)", tc.path, tc.langName, got, bage.LangText)
			}
		})
	}
}
